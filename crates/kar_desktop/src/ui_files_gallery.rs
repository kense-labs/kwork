//! Document library for open Kantor editors, workspace files and editable samples.
use gpui::{prelude::*, *};
use kui::{
    components::pro_chrome::{pro_mix_color, pro_view_transition, pro_view_transition_fill},
    primitives::pro_icons::{ProIcon, pro_icon},
};
use std::{collections::HashSet, path::PathBuf};

use crate::{
    studio_hub::WorkspaceTreeItem,
    types::OfficeKind,
    ui_motion::{
        Tactile,
        selection::{Group, SelectionStrip},
        soft_button_sm,
    },
    ui_primitives::{
        FS_META, FS_TAG, FS_UI, MiniDocPreviewKind, R_CARD, R_CTRL, R_PILL, StudioPalette,
        clean_display_doc_name, pane_empty, render_doc_outline_icon,
        render_mini_doc_artwork, render_office_chip, section_heading, workspace_page,
    },
    workbench::KarWorkbench,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum DocFilter {
    All,
    Word,
    Excel,
    Ppt,
    Markdown,
    Pdf,
}

impl DocFilter {
    fn matches(self, kind: OfficeKind) -> bool {
        match self {
            Self::All => true,
            Self::Word => kind == OfficeKind::Word,
            Self::Excel => kind == OfficeKind::Excel,
            Self::Ppt => kind == OfficeKind::Ppt,
            Self::Markdown => kind == OfficeKind::Markdown,
            Self::Pdf => kind == OfficeKind::Pdf,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Word => "word",
            Self::Excel => "excel",
            Self::Ppt => "ppt",
            Self::Markdown => "markdown",
            Self::Pdf => "pdf",
        }
    }
}

fn collect_documents<'a>(
    items: &'a [WorkspaceTreeItem],
    result: &mut Vec<(&'a WorkspaceTreeItem, OfficeKind)>,
) {
    for item in items {
        if item.is_dir {
            collect_documents(&item.children, result);
        } else if let Some(kind) = OfficeKind::for_path(&item.rel_path) {
            result.push((item, kind));
        }
    }
}

impl KarWorkbench {
    pub(crate) fn render_office_gallery_screen(
        &mut self,
        avail_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = StudioPalette::get(cx);
        let loc = self.ui_locale;
        let workspace = self.effective_workspace_dir();
        let filter_state =
            window.use_keyed_state("office-gallery-kind-filter", cx, |_, _| DocFilter::All);
        let active_filter = *filter_state.read(cx);

        let open = soft_button_sm("gallery-open", loc.pick("打开文件", "Open file"), &s)
            .child(pro_icon(ProIcon::Folder, 12.5, s.muted))
            .on_press(cx, |this, win, cx| this.pick_documents(win, cx));
        let toolbar = self.workspace_toolbar(
            loc.pick("文档", "Documents"),
            Some(open.into_any_element()),
            &s,
            window,
        );

        let filter_for_strip = filter_state.clone();
        let filter_strip = SelectionStrip::options(
            "office-gallery-filter-strip",
            loc.pick("按格式筛选", "Filter by format"),
            Group::Choices,
            [
                (DocFilter::All, loc.pick("全部", "All")),
                (DocFilter::Word, loc.pick("文档", "Docs")),
                (DocFilter::Excel, loc.pick("表格", "Sheets")),
                (DocFilter::Ppt, loc.pick("演示", "Slides")),
                (DocFilter::Markdown, "Markdown"),
                (DocFilter::Pdf, "PDF"),
            ],
            active_filter,
            &s,
            cx,
            move |_, next, _, cx| {
                filter_for_strip.update(cx, |cur, cx| {
                    *cur = next;
                    cx.notify();
                });
            },
        );

        let search_and_filter = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(self.collection_search_field(self.documents_search.clone(), &s, cx)),
            )
            .child(filter_strip);

        let query = self.documents_search.read(cx).value().trim().to_lowercase();
        let mut content = workspace_page()
            .px(px(if avail_w < 600. { 16. } else { 28. }))
            .pt(px(16.))
            .pb(px(32.))
            .gap(px(26.))
            .child(search_and_filter);

        // ── 1. Blank Document Creation & PDF Opener Grid ──────────────────────
        let formats = [
            (
                OfficeKind::Word,
                loc.pick("文本文档", "Document"),
                loc.pick("排版与审阅", "Rich layout"),
                MiniDocPreviewKind::Document,
                0x3168bc,
            ),
            (
                OfficeKind::Excel,
                loc.pick("电子表格", "Spreadsheet"),
                loc.pick("公式与图表", "Formulas & charts"),
                MiniDocPreviewKind::Spreadsheet,
                0x287351,
            ),
            (
                OfficeKind::Ppt,
                loc.pick("演示文稿", "Presentation"),
                loc.pick("幻灯片画布", "Slide canvas"),
                MiniDocPreviewKind::Presentation,
                0xb45535,
            ),
            (
                OfficeKind::Markdown,
                loc.pick("Markdown", "Markdown"),
                loc.pick("双栏实时排版", "Live GFM studio"),
                MiniDocPreviewKind::Document,
                0x334155,
            ),
            (
                OfficeKind::Pdf,
                loc.pick("PDF 文档", "PDF Document"),
                loc.pick("批注与签章", "Markup & sign"),
                MiniDocPreviewKind::Pdf,
                0xc23b3b,
            ),
        ];
        let compact = avail_w < 540.;
        let mut cards = div()
            .flex()
            .gap(px(12.))
            .when(compact, |d| d.flex_col())
            .when(!compact, |d| d.flex_wrap());
        for (i, (kind, label, sublabel, preview, color)) in formats.into_iter().enumerate() {
            let is_pdf = kind == OfficeKind::Pdf;
            cards = cards.child(
                Tactile::soft(("new-document", i), &s)
                    .fills(s.card, pro_mix_color(s.card, s.ink, 0.04))
                    .outlined(s.line_soft, s.line_strong)
                    .flex_1()
                    .when(!compact, |b| b.min_w(px(196.)))
                    .when(compact, |b| b.min_w_0())
                    .max_w_full()
                    .h(px(if compact { 60. } else { 96. }))
                    .px(px(14.))
                    .gap(px(12.))
                    .radius(R_CARD)
                    .when(!compact, |b| {
                        b.child(render_mini_doc_artwork(
                            kind.short_tag(),
                            rgb(color).into(),
                            preview,
                            &s,
                        ))
                    })
                    .when(compact, |b| {
                        b.child(render_doc_outline_icon(kind, 18., s.text))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.font_size(FS_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(sublabel),
                            ),
                    )
                    .child(
                        div()
                            .size(px(24.))
                            .flex_none()
                            .rounded(px(R_CTRL))
                            .bg(s.soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(pro_icon(
                                if is_pdf { ProIcon::Folder } else { ProIcon::Plus },
                                12.5,
                                s.muted,
                            )),
                    )
                    .on_press(cx, move |this, win, cx| {
                        if is_pdf {
                            this.pick_documents(win, cx);
                        } else {
                            this.open_blank_office_tab(kind, win, cx);
                        }
                    }),
            );
        }
        content = content.child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(section_heading(
                    loc.pick("新建与打开", "Create or open"),
                    None,
                    &s,
                ))
                .child(cards),
        );

        // ── 2. Open & Workspace Documents (Filtered Smoothly) ─────────────────
        let mut list = div().flex().flex_col().gap(px(2.));
        let mut open_paths = HashSet::new();
        let mut count = 0;
        for (idx, tab) in self.office_tabs.iter().enumerate() {
            if let Some(path) = tab.path(cx) {
                open_paths.insert(path);
            }
            if !active_filter.matches(tab.kind) {
                continue;
            }
            let name = clean_display_doc_name(&tab.doc_name(cx));
            if !name.to_lowercase().contains(&query) {
                continue;
            }
            let dirty = tab.is_dirty(cx);
            let tab_id = tab.id;
            let is_demo = tab.is_demo;
            let status = if dirty {
                loc.pick("未保存修改", "Unsaved changes")
            } else {
                loc.pick("编辑中（右键可重命名）", "Open (right-click to rename)")
            };
            list = list.child(
                div()
                    .w_full()
                    .when(!is_demo, |d| {
                        d.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, win, cx| {
                                cx.stop_propagation();
                                this.open_rename_office_tab_dialog(tab_id, win, cx);
                            }),
                        )
                    })
                    .child(
                        document_row(("library-tab", idx), tab.kind, name, status.to_owned(), dirty, &s, cx)
                            .on_press(cx, move |this, win, cx| this.activate_office_tab(idx, win, cx)),
                    ),
            );
            count += 1;
        }
        let mut files = Vec::new();
        collect_documents(&self.workspace_tree, &mut files);
        for (n, (item, kind)) in files.into_iter().enumerate() {
            if !active_filter.matches(kind)
                || open_paths.contains(&workspace.join(&item.rel_path))
                || !item
                    .rel_path
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
            {
                continue;
            }
            let path: PathBuf = item.rel_path.clone();
            let abs_for_rename = workspace.join(&item.rel_path);
            let directory = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| loc.pick("工作区根目录", "Workspace").to_owned());
            list = list.child(
                div()
                    .w_full()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, win, cx| {
                            cx.stop_propagation();
                            this.open_rename_workspace_file_dialog(
                                abs_for_rename.clone(),
                                win,
                                cx,
                            );
                        }),
                    )
                    .child(
                        document_row(("library-file", n), kind, item.name.clone(), directory, false, &s, cx)
                            .on_press(cx, move |this, win, cx| {
                                this.open_workspace_any_file(path.clone(), win, cx)
                            }),
                    ),
            );
            count += 1;
        }

        let docs_block = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section_heading(
                loc.pick("工作区文档", "Workspace documents"),
                Some(count),
                &s,
            ))
            .when(count > 0, |d| d.child(list))
            .when(count == 0, |d| {
                d.child(
                    div()
                        .rounded(px(R_CARD))
                        .bg(s.tray.opacity(0.55))
                        .child(pane_empty(
                            pro_icon(ProIcon::PageDoc, 18., s.muted),
                            if query.is_empty() && active_filter == DocFilter::All {
                                loc.pick("暂无工作区办公文档", "No workspace documents yet")
                            } else {
                                loc.pick("没有符合筛选条件的文档", "No matching documents")
                            },
                            if query.is_empty() && active_filter == DocFilter::All {
                                loc.pick(
                                    "可从上方新建空白文档、打开本地文件，或直接体验下方智能体协同示例。",
                                    "Create a blank document above, open a local file, or start from a sample below.",
                                )
                            } else {
                                loc.pick(
                                    "试试切换格式筛选标签，或清空搜索关键词。",
                                    "Try switching the format filter or clearing your search.",
                                )
                            },
                            &s,
                        )),
                )
            });
        content = content.child(pro_view_transition(
            "office-gallery-docs-vtx",
            active_filter.key(),
            docs_block,
        ));

        // ── 3. Curated Editable Samples with One-Click AI Co-Authoring ────────
        let mut samples = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section_heading(
                loc.pick("从精选示例起步", "Start from a sample"),
                None,
                &s,
            ));
        for (i, (kind, file, title, desc, prompt)) in [
            (
                OfficeKind::Word,
                "sample_minutes.docx",
                loc.pick("项目周会与决议纪要", "Meeting minutes"),
                loc.pick("多级标题、议程列表与待办跟进示例", "Structured headings & action items"),
                loc.pick(
                    "请整理这份会议纪要中的核心决议与待办负责人，并补充执行时间表。",
                    "Summarize the decisions and action items in these minutes.",
                ),
            ),
            (
                OfficeKind::Excel,
                "sample_formulas.xlsx",
                loc.pick("研发预算与动态公式表", "Budget & formulas workbook"),
                loc.pick("跨单元格联动计算、单价汇总与异常核验", "Live formulas, totals & review"),
                loc.pick(
                    "请核对这份预算表里的公式与单价，指出需要重点复查的项目。",
                    "Check the formulas in this budget and flag entries to review.",
                ),
            ),
            (
                OfficeKind::Ppt,
                "sample_deck.pptx",
                loc.pick("年度产品路线图演示", "Product roadmap presentation"),
                loc.pick("多页幻灯片结构、数据图表与演讲者备注", "Slides, charts & speaker notes"),
                loc.pick(
                    "请梳理这份演示文稿的叙事结构，给出逐页精简与视觉优化建议。",
                    "Review the structure of this deck and suggest edits slide by slide.",
                ),
            ),
            (
                OfficeKind::Markdown,
                "sample_guide.md",
                loc.pick("研发技术方案与里程碑文稿", "Engineering RFC & milestones"),
                loc.pick("实时双栏排版、章节大纲、表格与任务清单", "Live split GFM, outline, tables & tasks"),
                loc.pick(
                    "请审阅这份 Markdown 技术方案的结构与里程碑表，并补充风险应对章节。",
                    "Review this Markdown RFC and add a risk-mitigation section.",
                ),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if !active_filter.matches(kind) {
                continue;
            }
            samples = samples.child(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(R_CARD))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        Tactile::ghost(("sample-open", i), &s)
                            .flex_1()
                            .min_w(px(200.))
                            .min_h(px(40.))
                            .px(px(6.))
                            .gap(px(12.))
                            .child(render_office_chip(kind, &s))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(s.font_size(FS_UI))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child(desc),
                                    ),
                            )
                            .on_press(cx, move |this, win, cx| {
                                this.open_working_sample(file, win, cx);
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                soft_button_sm(
                                    ("sample-open-btn", i),
                                    loc.pick("打开副本", "Open copy"),
                                    &s,
                                )
                                .on_press(cx, move |this, win, cx| {
                                    this.open_working_sample(file, win, cx);
                                }),
                            )
                            .child(
                                Tactile::soft(("sample-draft", i), &s)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .radius(R_CTRL)
                                    .gap(px(5.))
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(pro_icon(ProIcon::Bolt, 11.5, s.pro.accent_info))
                                    .child(loc.pick("并排提问", "Ask AI"))
                                    .on_press(cx, move |this, win, cx| {
                                        if this.open_working_sample(file, win, cx) {
                                            this.fill_starter_prompt(prompt, win, cx);
                                            this.composer_editor
                                                .update(cx, |ed, cx| ed.focus(win, cx));
                                        }
                                    }),
                            ),
                    ),
            );
        }
        content = content.child(samples);

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(
                div()
                    .id("document-library-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(pro_view_transition_fill(
                        "office-gallery-stage-vtx",
                        "office-gallery",
                        content,
                    )),
            )
            .into_any_element()
    }
}

fn document_row(
    id: impl Into<ElementId>,
    kind: OfficeKind,
    title: String,
    detail: String,
    dirty: bool,
    s: &StudioPalette,
    cx: &App,
) -> Tactile {
    Tactile::ghost(id, s)
        .w_full()
        .min_h(px(46.))
        .px(px(10.))
        .radius(R_CTRL)
        .gap(px(12.))
        .child(render_office_chip(kind, s))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(s.font_size(FS_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.ink)
                .child(title),
        )
        .when(dirty, |r| {
            r.child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(R_PILL))
                    .bg(s.pro.amber_soft)
                    .font_family(crate::ui_primitives::ui_font(cx))
                    .text_size(px(FS_TAG))
                    .text_color(s.pro.amber_ink)
                    .child("●"),
            )
        })
        .child(
            div()
                .min_w_0()
                .max_w(px(220.))
                .truncate()
                .font_family(crate::ui_primitives::ui_font(cx))
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child(detail),
        )
        .child(div().flex_none().child(pro_icon(ProIcon::ChevronRight, 13., s.muted)))
}
