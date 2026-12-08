//! Visual Studio-grade Visual UI & Shader Live Designer tool window for KDE.
//!
//! - Renders a live interactive wireframe/styled canvas + DOM/XAML hierarchy tree + two-way
//!   Property Inspector for HTML, JSX, TSX, XAML, SVG, Vue, and Svelte files.
//! - Renders a live GPU Shader Inspector (entry points, resource bindings, exact `std140`/WGSL
//!   struct byte-offset layout tables, and procedural RGB color swatches) for WGSL, GLSL, HLSL,
//!   and Metal shaders.
//! - Uses an O(1) `(SourceKey, edit_generation)` cache so hover/scroll frames incur zero parsing
//!   and zero string allocations.

use gpui::{prelude::*, *};
use kui::primitives::{
    editor::{EditEvent, Editor, InputMode},
    pro_icons::{ProIcon, pro_icon},
};

use super::{KarWorkbench, build_tasks::SourceLocation, source::SourceKey};
use crate::{
    ide_visual_designer::{
        DesignDocument, DesignElement, DesignerKind, ShaderInspection, apply_design_property_edit,
        detect_designer_kind, inspect_shader_source, parse_hex_color, parse_ui_markup,
    },
    ui_motion::{Tactile, soft_button_sm},
    ui_primitives::{FS_META, FS_TAG, StudioPalette, mono_font},
};

#[derive(Default)]
pub(crate) struct VisualDesignerWorkbench {
    cache_key: Option<(SourceKey, u64)>,
    pub(crate) kind: Option<DesignerKind>,
    pub(crate) ui_doc: Option<DesignDocument>,
    pub(crate) shader_info: Option<ShaderInspection>,
    pub(crate) selected_node_id: Option<usize>,
    pub(crate) prop_name_input: Option<Entity<Editor>>,
    pub(crate) prop_value_input: Option<Entity<Editor>>,
    pub(crate) inputs_synced_for: Option<(SourceKey, Option<usize>)>,
    pub(crate) show_tree: bool,
}

impl VisualDesignerWorkbench {
    pub(crate) fn clear(&mut self) {
        self.cache_key = None;
        self.kind = None;
        self.ui_doc = None;
        self.shader_info = None;
        self.selected_node_id = None;
        self.inputs_synced_for = None;
    }
}

impl KarWorkbench {
    pub(crate) fn ensure_visual_designer_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        if self.visual_designer.prop_name_input.is_none() {
            let ed = cx.new(|cx| {
                let mut e = Editor::new("Designer Property Name", InputMode::Single, window, cx);
                e.set_placeholder(loc.pick("属性名 (text / class / background)", "Property (text / background)"));
                e.font_size = FS_META;
                e
            });
            cx.subscribe_in(&ed, window, |this, _, ev: &EditEvent, window, cx| {
                if matches!(ev, EditEvent::Submitted) {
                    this.visual_designer_apply_property(window, cx);
                }
            })
            .detach();
            self.visual_designer.prop_name_input = Some(ed);
        }
        if self.visual_designer.prop_value_input.is_none() {
            let ed = cx.new(|cx| {
                let mut e = Editor::new("Designer Property Value", InputMode::Single, window, cx);
                e.set_placeholder(loc.pick("属性值（回车写回源码）", "Value (Enter applies to source)"));
                e.font_size = FS_META;
                e
            });
            cx.subscribe_in(&ed, window, |this, _, ev: &EditEvent, window, cx| {
                if matches!(ev, EditEvent::Submitted) {
                    this.visual_designer_apply_property(window, cx);
                }
            })
            .detach();
            self.visual_designer.prop_value_input = Some(ed);
        }
    }

    pub(crate) fn sync_visual_designer_cache(&mut self, cx: &App) {
        let Some(rel_path) = self.active_source_path() else {
            self.visual_designer.clear();
            return;
        };
        let key = (self.panel_workspace.clone(), rel_path.clone());
        let Some(doc) = self.source_documents.get(&key) else {
            self.visual_designer.clear();
            return;
        };
        let edit_gen = doc.edit_generation;
        if self.visual_designer.cache_key.as_ref() == Some(&(key.clone(), edit_gen)) {
            return;
        }
        let kind = detect_designer_kind(&rel_path);
        self.visual_designer.cache_key = Some((key, edit_gen));
        self.visual_designer.kind = Some(kind);
        match kind {
            DesignerKind::Html | DesignerKind::Jsx | DesignerKind::Xaml | DesignerKind::Svg => {
                let text = doc.editor.read(cx).value().to_string();
                let parsed = parse_ui_markup(&text, &rel_path);
                let first_id = parsed.roots.first().map(|r| r.id);
                let keep_sel = self
                    .visual_designer
                    .selected_node_id
                    .filter(|&id| parsed.find_by_id(id).is_some());
                self.visual_designer.selected_node_id = keep_sel.or(first_id);
                self.visual_designer.ui_doc = Some(parsed);
                self.visual_designer.shader_info = None;
            }
            DesignerKind::Shader(lang) => {
                let text = doc.editor.read(cx).value().to_string();
                self.visual_designer.shader_info = Some(inspect_shader_source(&text, lang));
                self.visual_designer.ui_doc = None;
                self.visual_designer.selected_node_id = None;
            }
            DesignerKind::Unsupported => {
                self.visual_designer.ui_doc = None;
                self.visual_designer.shader_info = None;
                self.visual_designer.selected_node_id = None;
            }
        }
    }

    pub(crate) fn visual_designer_select_node(
        &mut self,
        node_id: usize,
        jump_line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.visual_designer.selected_node_id = Some(node_id);
        self.ensure_visual_designer_inputs(window, cx);
        if let Some(el) = self
            .visual_designer
            .ui_doc
            .as_ref()
            .and_then(|d| d.find_by_id(node_id))
            .cloned()
        {
            let default_prop = if !el.text.is_empty() {
                ("text".to_string(), el.text.clone())
            } else if let Some(bg) = el.effective_bg() {
                ("background".to_string(), bg)
            } else if !el.classes.is_empty() {
                ("class".to_string(), el.classes.join(" "))
            } else {
                ("text".to_string(), String::new())
            };
            if let Some(pname) = &self.visual_designer.prop_name_input {
                pname.update(cx, |e, cx| e.set_value(default_prop.0, window, cx));
            }
            if let Some(pval) = &self.visual_designer.prop_value_input {
                pval.update(cx, |e, cx| e.set_value(default_prop.1, window, cx));
            }
        }
        if let Some(rel_path) = self.active_source_path() {
            self.open_source_at(
                SourceLocation {
                    path: rel_path,
                    line: jump_line,
                    column: 0,
                    utf16_column: false,
                },
                window,
                cx,
            );
        }
        cx.notify();
    }

    pub(crate) fn visual_designer_apply_property_direct(
        &mut self,
        node_id: usize,
        prop: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_visual_designer_cache(cx);
        let Some(rel_path) = self.active_source_path() else {
            return false;
        };
        let key = (self.panel_workspace.clone(), rel_path.clone());
        let Some(editor) = self.source_documents.get(&key).map(|d| d.editor.clone()) else {
            return false;
        };
        let Some(kind) = self.visual_designer.kind else {
            return false;
        };
        let Some(el) = self
            .visual_designer
            .ui_doc
            .as_ref()
            .and_then(|d| d.find_by_id(node_id))
            .cloned()
        else {
            return false;
        };
        let source = editor.read(cx).value().to_string();
        let Some(updated) = apply_design_property_edit(&source, kind, &el, prop, value) else {
            return false;
        };
        if updated == source {
            return false;
        }
        editor.update(cx, |ed, cx| ed.replace_all(&updated, window, cx));
        // Force immediate re-parse on next frame
        self.visual_designer.cache_key = None;
        self.sync_visual_designer_cache(cx);
        self.notify_toast(
            format!(
                "{}: <{}> {} = \"{}\"",
                self.ui_locale
                    .pick("可视化设计器已双向同步到源码", "Designer synced to source"),
                el.tag,
                prop,
                value
            ),
            cx,
        );
        cx.notify();
        true
    }

    pub(crate) fn visual_designer_apply_property(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node_id) = self.visual_designer.selected_node_id else {
            return;
        };
        let prop = self
            .visual_designer
            .prop_name_input
            .as_ref()
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let val = self
            .visual_designer
            .prop_value_input
            .as_ref()
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        if !self.visual_designer_apply_property_direct(node_id, &prop, &val, window, cx) {
            self.notify_warning(
                self.ui_locale.pick(
                    "无法应用该属性修改（值未变化或当前属性不受支持）",
                    "Could not apply property edit (unchanged or unsupported property)",
                ),
                cx,
            );
        }
    }

    fn sync_visual_designer_inputs_for_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((key, _)) = self.visual_designer.cache_key.clone() else {
            return;
        };
        let target = (key, self.visual_designer.selected_node_id);
        if self.visual_designer.inputs_synced_for.as_ref() == Some(&target) {
            return;
        }
        self.visual_designer.inputs_synced_for = Some(target);
        let default_prop = self
            .visual_designer
            .selected_node_id
            .and_then(|id| {
                self.visual_designer
                    .ui_doc
                    .as_ref()
                    .and_then(|d| d.find_by_id(id))
            })
            .map(|el| {
                if !el.text.is_empty() {
                    ("text".to_string(), el.text.clone())
                } else if let Some(bg) = el.effective_bg() {
                    ("background".to_string(), bg)
                } else if !el.classes.is_empty() {
                    ("class".to_string(), el.classes.join(" "))
                } else {
                    ("text".to_string(), String::new())
                }
            });
        if let Some((pk, pv)) = default_prop {
            if let Some(pname) = &self.visual_designer.prop_name_input {
                pname.update(cx, |e, cx| e.set_value(pk, window, cx));
            }
            if let Some(pval) = &self.visual_designer.prop_value_input {
                pval.update(cx, |e, cx| e.set_value(pv, window, cx));
            }
        }
    }

    pub(crate) fn render_visual_designer_panel(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_visual_designer_inputs(window, cx);
        self.sync_visual_designer_cache(cx);
        self.sync_visual_designer_inputs_for_selection(window, cx);
        let loc = self.ui_locale;
        let active_name = self
            .active_source_path()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let kind = self.visual_designer.kind.unwrap_or(DesignerKind::Unsupported);

        let kind_badge = match kind {
            DesignerKind::Html => "HTML / Web",
            DesignerKind::Jsx => "JSX / TSX",
            DesignerKind::Xaml => "XAML / UI",
            DesignerKind::Svg => "SVG Vector",
            DesignerKind::Shader(lang) => lang.label(),
            DesignerKind::Unsupported => loc.pick("未选择设计文件", "No Design File"),
        };

        let is_html = matches!(kind, DesignerKind::Html | DesignerKind::Svg);
        let header = div()
            .flex_none()
            .px(px(10.))
            .py(px(6.))
            .border_b_1()
            .border_color(s.line_soft)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .child(pro_icon(ProIcon::Sparkles, 13., s.primary))
                    .child(
                        div()
                            .text_size(px(FS_TAG))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick("可视化设计器", "Visual Designer")),
                    )
                    .child(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(s.card)
                            .border_1()
                            .border_color(s.line_soft)
                            .font_family(mono_font(cx))
                            .text_size(px(10.))
                            .text_color(s.primary)
                            .child(kind_badge),
                    )
                    .when(!active_name.is_empty(), |h| {
                        h.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(mono_font(cx))
                                .text_size(px(10.5))
                                .text_color(s.muted)
                                .child(active_name),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(self.visual_designer.ui_doc.is_some(), |r| {
                        r.child(
                            soft_button_sm(
                                "vdes-toggle-tree",
                                if self.visual_designer.show_tree {
                                    loc.pick("画布视图", "Canvas")
                                } else {
                                    loc.pick("DOM 树", "DOM Tree")
                                },
                                s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.visual_designer.show_tree = !wb.visual_designer.show_tree;
                                cx.notify();
                            }),
                        )
                    })
                    .when(is_html, |r| {
                        r.child(
                            soft_button_sm(
                                "vdes-open-webview",
                                loc.pick("浏览器预览", "WebView"),
                                s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                if let Some(rel) = wb.active_source_path() {
                                    let abs = wb.panel_workspace.join(rel);
                                    #[cfg(not(test))]
                                    if let Ok(file_url) = url::Url::from_file_path(&abs) {
                                        cx.open_url(file_url.as_str());
                                    }
                                    #[cfg(test)]
                                    let _ = abs;
                                    wb.notify_toast(
                                        wb.ui_locale
                                            .pick("已在系统浏览器打开实时预览", "Opened live preview in browser"),
                                        cx,
                                    );
                                }
                            }),
                        )
                    }),
            );

        let mut body = div()
            .id("kde-visual-designer-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.));

        if let Some(doc) = self.visual_designer.ui_doc.clone() {
            let selected_id = self.visual_designer.selected_node_id;
            if doc.roots.is_empty() {
                body = body.child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick(
                            "未检测到可渲染的 UI 元素标签（请编写 HTML / JSX / XAML / SVG 标签）。",
                            "No renderable UI tags detected in this file yet.",
                        )),
                );
            } else if self.visual_designer.show_tree {
                // Element Hierarchy Tree
                let flat = doc.flatten();
                let mut tree = div().flex().flex_col().gap(px(2.));
                for (depth, el) in flat.into_iter().take(60) {
                    let nid = el.id;
                    let line = el.line;
                    let is_sel = selected_id == Some(nid);
                    tree = tree.child(
                        Tactile::ghost(("vdes-tree-node", nid), s)
                            .w_full()
                            .h(px(22.))
                            .pl(px(6. + (depth.min(8) as f32) * 12.))
                            .pr(px(6.))
                            .justify_between()
                            .lit(is_sel)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono_font(cx))
                                    .text_size(px(11.))
                                    .text_color(if is_sel { s.primary } else { s.ink })
                                    .child(if el.text.is_empty() {
                                        el.display_label()
                                    } else {
                                        format!("{} \"{}\"", el.display_label(), el.text)
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(mono_font(cx))
                                    .text_size(px(10.))
                                    .text_color(s.muted)
                                    .child(format!("L{}", line + 1)),
                            )
                            .on_press(cx, move |wb, window, cx| {
                                wb.visual_designer_select_node(nid, line, window, cx);
                            }),
                    );
                }
                body = body.child(tree);
            } else {
                // Interactive Live Visual Canvas
                let mut canvas = div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .flex_col()
                    .gap(px(6.));
                for root in doc.roots.iter().take(8) {
                    canvas = canvas.child(render_canvas_node(root, selected_id, 0, s, cx));
                }
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.muted)
                                .child(format!(
                                    "{} ({} {})",
                                    loc.pick("实时画布（点击元素选中并跳转源码）", "Live Canvas (click to select & jump)"),
                                    doc.total_nodes,
                                    loc.pick("节点", "nodes")
                                )),
                        ),
                );
                body = body.child(canvas);
            }

            // Two-Way Property Inspector
            if let Some(sel_el) = selected_id.and_then(|id| doc.find_by_id(id)).cloned() {
                let mut inspector = div()
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.primary.opacity(0.4))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono_font(cx))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.primary)
                                    .child(format!(
                                        "{} · {} (L{})",
                                        loc.pick("双向属性检查器", "Two-Way Property Inspector"),
                                        sel_el.display_label(),
                                        sel_el.line + 1
                                    )),
                            ),
                    );

                // Quick property selector chips
                let quick_props: Vec<(&'static str, String)> = vec![
                    ("text", sel_el.text.clone()),
                    ("class", sel_el.classes.join(" ")),
                    ("background", sel_el.effective_bg().unwrap_or_default()),
                    ("color", sel_el.effective_fg().unwrap_or_default()),
                    (
                        "padding",
                        sel_el
                            .inline_style
                            .get("padding")
                            .cloned()
                            .unwrap_or_default(),
                    ),
                ];
                let mut chips = div().flex().flex_wrap().gap(px(4.));
                for (q_idx, (pk, pv)) in quick_props.into_iter().enumerate() {
                    let pk_s = pk.to_string();
                    chips = chips.child(
                        soft_button_sm(("vdes-prop-chip", q_idx), pk, s).on_press(
                            cx,
                            move |wb, window, cx| {
                                if let Some(ed) = &wb.visual_designer.prop_name_input {
                                    ed.update(cx, |e, cx| e.set_value(pk_s.clone(), window, cx));
                                }
                                if let Some(ed) = &wb.visual_designer.prop_value_input {
                                    ed.update(cx, |e, cx| e.set_value(pv.clone(), window, cx));
                                }
                                cx.notify();
                            },
                        ),
                    );
                }
                inspector = inspector.child(chips);

                if let (Some(pn), Some(pv)) = (
                    self.visual_designer.prop_name_input.clone(),
                    self.visual_designer.prop_value_input.clone(),
                ) {
                    inspector = inspector.child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(96.))
                                    .h(px(26.))
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(s.line_soft)
                                    .bg(s.surface)
                                    .flex()
                                    .items_center()
                                    .child(div().flex_1().min_w_0().h_full().child(pn)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(110.))
                                    .h(px(26.))
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(s.line_soft)
                                    .bg(s.surface)
                                    .flex()
                                    .items_center()
                                    .child(div().flex_1().min_w_0().h_full().child(pv)),
                            )
                            .child(
                                soft_button_sm(
                                    "vdes-apply-prop",
                                    loc.pick("⚡ 写回源码", "⚡ Apply"),
                                    s,
                                )
                                .on_press(cx, |wb, window, cx| {
                                    wb.visual_designer_apply_property(window, cx);
                                }),
                            ),
                    );
                }
                body = body.child(inspector);
            }
        } else if let Some(shader) = self.visual_designer.shader_info.clone() {
            // Shader Live Inspector
            body = body.child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ink)
                    .child(format!(
                        "{} · {} {} · {} {} · {} {}",
                        loc.pick("着色器管线概览", "Shader Pipeline"),
                        shader.entry_points.len(),
                        loc.pick("入口", "entries"),
                        shader.bindings.len(),
                        loc.pick("绑定", "bindings"),
                        shader.structs.len(),
                        loc.pick("缓冲区结构", "structs")
                    )),
            );

            // Procedural color constant swatches
            if !shader.preview_colors.is_empty() {
                let mut swatches = div().flex().flex_wrap().gap(px(6.));
                for (label, hex) in &shader.preview_colors {
                    swatches = swatches.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(5.))
                            .bg(s.card)
                            .border_1()
                            .border_color(s.line_soft)
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded(px(3.))
                                    .bg(Hsla::from(rgb(*hex)))
                                    .border_1()
                                    .border_color(s.line_strong),
                            )
                            .child(
                                div()
                                    .font_family(mono_font(cx))
                                    .text_size(px(10.5))
                                    .text_color(s.ink)
                                    .child(label.clone()),
                            ),
                    );
                }
                body = body.child(swatches);
            }

            // Entry Points
            if !shader.entry_points.is_empty() {
                let mut ep_row = div().flex().flex_wrap().gap(px(4.));
                for (idx, ep) in shader.entry_points.iter().enumerate() {
                    let line = ep.line;
                    ep_row = ep_row.child(
                        soft_button_sm(
                            ("vdes-shader-ep", idx),
                            format!("@{} {} (L{})", ep.stage, ep.name, line + 1),
                            s,
                        )
                        .on_press(cx, move |wb, window, cx| {
                            if let Some(rel) = wb.active_source_path() {
                                wb.open_source_at(
                                    SourceLocation {
                                        path: rel,
                                        line,
                                        column: 0,
                                        utf16_column: false,
                                    },
                                    window,
                                    cx,
                                );
                            }
                        }),
                    );
                }
                body = body.child(ep_row);
            }

            // Bindings
            if !shader.bindings.is_empty() {
                body = body.child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.muted)
                        .child(loc.pick("资源绑定 (Uniform / Storage)", "Resource Bindings")),
                );
                for b in &shader.bindings {
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .px(px(7.))
                            .py(px(3.))
                            .rounded(px(4.))
                            .bg(s.card)
                            .font_family(mono_font(cx))
                            .text_size(px(11.))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(s.pro.amber_ink)
                                    .child(format!(
                                        "g{} b{}",
                                        b.group.map(|g| g.to_string()).unwrap_or_else(|| "-".into()),
                                        b.binding.map(|x| x.to_string()).unwrap_or_else(|| "-".into())
                                    )),
                            )
                            .child(div().flex_1().min_w_0().truncate().text_color(s.ink).child(b.name.clone()))
                            .child(div().flex_none().max_w(px(120.)).truncate().text_color(s.pro.accent_info).child(b.ty.clone())),
                    );
                }
            }

            // Exact GPU std140 / WGSL struct byte-offset tables
            for st in &shader.structs {
                let mut card = div()
                    .p(px(7.))
                    .rounded(px(6.))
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
                            .font_family(mono_font(cx))
                            .text_size(px(11.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(format!("struct {}", st.name)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(s.primary)
                                    .child(format!("{}B (align {})", st.total_size, st.alignment)),
                            ),
                    );
                for f in &st.fields {
                    card = card.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .font_family(mono_font(cx))
                            .text_size(px(10.5))
                            .child(div().flex_none().w(px(52.)).text_color(s.muted).child(format!("+{}B", f.offset)))
                            .child(div().flex_1().min_w_0().truncate().text_color(s.ink).child(f.name.clone()))
                            .child(div().flex_none().max_w(px(120.)).truncate().text_color(s.pro.accent_info).child(format!("{} ({}B)", f.ty, f.size))),
                    );
                }
                body = body.child(card);
            }
        } else {
            body = body.child(
                div()
                    .p(px(10.))
                    .rounded(px(6.))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick(
                                "打开 UI 或着色器文件即可激活实时可视化设计器",
                                "Open a UI or Shader file to activate the Live Visual Designer",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(s.muted)
                            .child(loc.pick(
                                "• UI 双向可视化画布 & 属性检查器：.html / .jsx / .tsx / .xaml / .svg / .vue / .svelte\n• GPU 着色器 std140 内存布局与色板分析：.wgsl / .glsl / .vert / .frag / .hlsl / .metal",
                                "• Two-Way UI Canvas & Property Inspector: .html / .jsx / .tsx / .xaml / .svg / .vue / .svelte\n• GPU Shader std140 Byte-Offset & Palette Inspector: .wgsl / .glsl / .vert / .frag / .hlsl / .metal",
                            )),
                    ),
            );
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(s.surface)
            .child(header)
            .child(body)
            .into_any_element()
    }
}

fn render_canvas_node(
    el: &DesignElement,
    selected_id: Option<usize>,
    depth: usize,
    s: &StudioPalette,
    cx: &mut Context<KarWorkbench>,
) -> Stateful<Div> {
    let nid = el.id;
    let line = el.line;
    let is_sel = selected_id == Some(nid);
    let custom_bg_hex = el.effective_bg().as_deref().and_then(parse_hex_color);
    let custom_bg = custom_bg_hex.map(|h| Hsla::from(rgb(h)));
    let custom_fg = el
        .effective_fg()
        .as_deref()
        .and_then(parse_hex_color)
        .map(|h| Hsla::from(rgb(h)));
    // Auto-contrast text against user-specified hex background in both Light & Dark IDE themes.
    let auto_fg = custom_fg.unwrap_or_else(|| {
        if let Some(hex) = custom_bg_hex {
            let r = ((hex >> 16) & 0xFF) as f32;
            let g = ((hex >> 8) & 0xFF) as f32;
            let b = (hex & 0xFF) as f32;
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            if luma < 140.0 {
                Hsla::from(rgb(0xF8FAFC))
            } else {
                Hsla::from(rgb(0x0F172A))
            }
        } else {
            s.ink
        }
    });
    let auto_tag_fg = if is_sel {
        s.primary
    } else if custom_bg_hex.is_some() {
        auto_fg.opacity(0.75)
    } else {
        s.muted
    };
    let is_button = matches!(
        el.tag.to_ascii_lowercase().as_str(),
        "button" | "a" | "input"
    );

    let bg = custom_bg.unwrap_or_else(|| {
        if is_button {
            s.primary.opacity(0.16)
        } else if depth % 2 == 0 {
            s.surface
        } else {
            s.card
        }
    });

    let mut box_div = div()
        .id(("vdes-canvas-node", nid))
        .cursor_pointer()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .bg(bg)
        .border_1()
        .border_color(if is_sel {
            s.primary
        } else if is_button {
            s.primary.opacity(0.45)
        } else {
            s.line_soft
        })
        .flex()
        .flex_col()
        .gap(px(4.))
        .on_click(cx.listener(move |wb, _, window, cx| {
            cx.stop_propagation();
            wb.visual_designer_select_node(nid, line, window, cx);
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .font_family(mono_font(cx))
                        .text_size(px(10.))
                        .text_color(auto_tag_fg)
                        .child(el.display_label()),
                )
                .when(!el.text.is_empty(), |r| {
                    r.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .font_weight(if is_button || el.tag.starts_with('h') {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(auto_fg)
                            .child(el.text.clone()),
                    )
                }),
        );

    if depth < 5 && !el.children.is_empty() {
        let mut child_wrap = div().flex().flex_col().gap(px(4.)).pl(px(6.));
        for child in el.children.iter().take(12) {
            child_wrap = child_wrap.child(render_canvas_node(child, selected_id, depth + 1, s, cx));
        }
        box_div = box_div.child(child_wrap);
    }
    box_div
}
