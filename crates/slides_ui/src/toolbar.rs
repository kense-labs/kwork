//! The Slides toolbar: slides (new / duplicate / delete), insert (text box,
//! rectangle, ellipse, picture), B / I / U and lists for the text being
//! edited, and Present.

use docs_engine::Toggle;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use kantor_ui::components::icon_button;
use kantor_ui::i18n::{self, tf};
use kantor_ui::{metrics::*, tokens};
use slides_engine::Geom;
use slides_pdf::PrintLayout;

use crate::SlidesView;
use crate::paint_menu::PaintKind;

type Run = fn(&mut SlidesView, &mut Window, &mut Context<SlidesView>);

fn tool(
    id: &'static str,
    icon: Lucide,
    tip: &'static str,
    active: bool,
    run: Run,
    cx: &mut Context<SlidesView>,
) -> Button {
    let view = cx.entity().downgrade();
    icon_button(id, icon, active, cx)
        .tooltip(kantor_ui::keys::localize_embedded_shortcut(tip))
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |v, cx| {
                run(v, window, cx);
                v.focus(window, cx);
            });
        })
}

fn separator(cx: &App) -> Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(ICON_LG)
        .mx(SPACE_2)
        .bg(tokens(cx).border)
}

pub(crate) fn render(view: &SlidesView, cx: &mut Context<SlidesView>) -> Stateful<Div> {
    let t = tokens(cx);
    let zoom_label = format!("{:.0}%", view.zoom() * 100.0);
    let reset_zoom = {
        let weak = cx.entity().downgrade();
        Button::new("slides-zoom-fit")
            .ghost()
            .xsmall()
            .tab_stop(false)
            .h(CONTROL_SM)
            .px(SPACE_3)
            .text_size(FONT_SMALL)
            .text_color(t.fg_muted)
            .tooltip(kantor_ui::keys::localize_embedded_shortcut(i18n::t("Fit Page")))
            .label(zoom_label)
            .on_click(move |_, window, cx| {
                let _ = weak.update(cx, |v, cx| {
                    v.zoom_to_fit(cx);
                    v.focus(window, cx);
                });
            })
    };
    h_flex()
        .id("slides-toolbar-strip")
        .flex_none()
        .w_full()
        .overflow_x_scroll()
        .h(CONTROL_LG + SPACE_3)
        .px(SPACE_4)
        .gap(SPACE_1)
        .bg(t.chrome)
        .border_b_1()
        .border_color(t.border)
        .child(tool(
            "slides-new",
            Lucide::SquarePlus,
            i18n::t("New slide · Ctrl+M"),
            false,
            |v, w, cx| v.new_slide_doc(w, cx),
            cx,
        ))
        .child(tool(
            "slides-duplicate",
            Lucide::CopyPlus,
            i18n::t("Duplicate slide · Ctrl+D"),
            false,
            |v, w, cx| v.duplicate_slide_doc(w, cx),
            cx,
        ))
        .child(tool(
            "slides-delete",
            Lucide::Delete,
            i18n::t("Delete slide"),
            false,
            |v, w, cx| v.delete_slide_doc(w, cx),
            cx,
        ))
        .child(separator(cx))
        .child(tool(
            "slides-text-box",
            Lucide::Type,
            i18n::t("Insert text box"),
            false,
            |v, w, cx| v.insert_text_box_doc(w, cx),
            cx,
        ))
        .child(tool(
            "slides-rect",
            Lucide::Square,
            i18n::t("Insert rectangle"),
            false,
            |v, w, cx| v.insert_shape_doc(Geom::Rect, w, cx),
            cx,
        ))
        .child(tool(
            "slides-ellipse",
            Lucide::Circle,
            i18n::t("Insert ellipse"),
            false,
            |v, w, cx| v.insert_shape_doc(Geom::Ellipse, w, cx),
            cx,
        ))
        .child(tool(
            "slides-image",
            Lucide::ImagePlus,
            i18n::t("Insert picture (PNG or JPEG)"),
            false,
            |v, w, cx| v.insert_image_doc(w, cx),
            cx,
        ))
        .when(view.object_target().is_some(), |d| {
            d.child(tool(
                "slides-edit-object",
                Lucide::SquarePen,
                i18n::t("Edit table or chart data"),
                false,
                |v, w, cx| v.edit_object_doc(w, cx),
                cx,
            ))
        })
        .child(crate::paint_menu::paint_button(view, PaintKind::Fill, cx))
        .child(crate::paint_menu::paint_button(view, PaintKind::Line, cx))
        .child(separator(cx))
        .map(|bar| {
            // Insertion and drawing controls stay visible while text
            // formatting moves into a menu in a narrow document pane.
            let formats: [(&str, Lucide, &'static str, bool, Run); 5] = [
                (
                    "slides-bold",
                    Lucide::Bold,
                    i18n::t("Bold · Ctrl+B"),
                    view.is_on(Toggle::Bold),
                    |v, w, cx| v.toggle_doc(Toggle::Bold, w, cx),
                ),
                (
                    "slides-italic",
                    Lucide::Italic,
                    i18n::t("Italic · Ctrl+I"),
                    view.is_on(Toggle::Italic),
                    |v, w, cx| v.toggle_doc(Toggle::Italic, w, cx),
                ),
                (
                    "slides-underline",
                    Lucide::Underline,
                    i18n::t("Underline · Ctrl+U"),
                    view.is_on(Toggle::Underline),
                    |v, w, cx| v.toggle_doc(Toggle::Underline, w, cx),
                ),
                (
                    "slides-bullets",
                    Lucide::List,
                    i18n::t("Bulleted list · Tab / Shift+Tab change the level"),
                    view.is_list(false),
                    |v, w, cx| v.toggle_list_doc(false, w, cx),
                ),
                (
                    "slides-numbering",
                    Lucide::ListOrdered,
                    i18n::t("Numbered list"),
                    view.is_list(true),
                    |v, w, cx| v.toggle_list_doc(true, w, cx),
                ),
            ];
            if view.compact {
                let editor = cx.entity().downgrade();
                let menu = icon_button("slides-more-formatting", Lucide::Ellipsis, false, cx)
                    .tab_stop(true)
                    .tooltip(i18n::t("More formatting"))
                    .dropdown_menu(move |mut menu, _, _| {
                        for (_, icon, label, active, run) in formats.iter() {
                            let editor = editor.clone();
                            let run = *run;
                            menu = menu.item(
                                PopupMenuItem::new(kantor_ui::keys::localize_embedded_shortcut(label))
                                    .icon(icon.clone())
                                    .checked(*active)
                                    .on_click(move |_, window, cx| {
                                        let _ = editor.update(cx, |view, cx| {
                                            run(view, window, cx);
                                            view.focus(window, cx);
                                        });
                                    }),
                            );
                        }
                        menu
                    });
                bar.child(menu)
            } else {
                formats
                    .into_iter()
                    .fold(bar, |bar, (id, icon, label, active, run)| {
                        bar.when(id == "slides-bullets", |b| b.child(separator(cx)))
                            .child(tool(id, icon, label, active, run, cx))
                    })
            }
        })
        .child(div().flex_1())
        .child(tool(
            "slides-zoom-out",
            Lucide::ZoomOut,
            i18n::t("Zoom out · Ctrl+-"),
            false,
            |v, _, cx| v.zoom_by(1.0 / ZOOM_STEP, cx),
            cx,
        ))
        .child(reset_zoom)
        .child(tool(
            "slides-zoom-in",
            Lucide::ZoomIn,
            i18n::t("Zoom in · Ctrl+="),
            false,
            |v, _, cx| v.zoom_by(ZOOM_STEP, cx),
            cx,
        ))
        .child(separator(cx))
        .child(tool(
            "slides-notes",
            Lucide::NotepadText,
            i18n::t("Speaker notes"),
            view.notes_open(),
            |v, w, cx| v.toggle_notes_doc(w, cx),
            cx,
        ))
        .child(print_button(cx))
        .child(tool(
            "slides-present",
            Lucide::Presentation,
            i18n::t("Present · F5 (Shift+F5 from this slide)"),
            false,
            |v, w, cx| v.present_doc(true, w, cx),
            cx,
        ))
}

/// Export as PDF and the print layouts (slides, notes pages, handouts).
fn print_button(cx: &mut Context<SlidesView>) -> impl IntoElement {
    let view = cx.entity().downgrade();
    icon_button("slides-print", Lucide::Printer, false, cx)
        .tab_stop(true)
        .tooltip(i18n::t("Print and export"))
        .dropdown_menu(move |menu, _, _| print_items(menu, &view))
}

fn print_items(menu: PopupMenu, view: &WeakEntity<SlidesView>) -> PopupMenu {
    let export = view.clone();
    let mut menu = menu
        .item(
            PopupMenuItem::new(i18n::t("Export as PDF…"))
                .icon(Lucide::FileDown)
                .on_click(move |_, window, cx| {
                    let _ = export.update(cx, |v, cx| v.export_pdf_doc(window, cx));
                }),
        )
        .separator();
    let layouts = [PrintLayout::Slides, PrintLayout::Notes]
        .into_iter()
        .chain(PrintLayout::HANDOUTS.map(PrintLayout::Handouts));
    for layout in layouts {
        let v = view.clone();
        let label = match layout {
            PrintLayout::Slides => i18n::t("Print slides…").to_owned(),
            PrintLayout::Notes => i18n::t("Print notes pages…").to_owned(),
            PrintLayout::Handouts(1) => i18n::t("Print handouts: 1 slide per page…").to_owned(),
            PrintLayout::Handouts(n) => tf("Print handouts: {} slides per page…", &[&n]),
        };
        let item = PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let _ = v.update(cx, |v, cx| v.print_layout_doc(layout, window, cx));
        });
        menu = menu.item(if layout == PrintLayout::Slides {
            item.icon(Lucide::Printer)
        } else {
            item
        });
    }
    menu
}
