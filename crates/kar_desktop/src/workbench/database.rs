//! Visual Studio-inspired SQLite Database Explorer tool window for KDE.
//! Auto-discovers `.db` / `.sqlite` / `.sqlite3` files in the workspace, inspects
//! tables/columns/row counts, and executes interactive SQL queries with tabular output.

use std::path::PathBuf;

use gpui::{prelude::*, *};
use kui::primitives::{
    editor::{EditEvent, Editor, InputMode},
    pro_icons::{ProIcon, pro_icon},
};

use super::KarWorkbench;
use crate::{
    ide_git_merge::{
        QueryResult, TableInfo, discover_sqlite_files, inspect_sqlite_schema,
        run_connection_query, run_sqlite_query,
    },
    ui_motion::{Tactile, soft_button_sm},
    ui_primitives::{FS_META, StudioPalette, mono_font},
};

#[derive(Default)]
pub(crate) struct DatabaseWorkbench {
    pub workspace: Option<PathBuf>,
    pub discovered_dbs: Vec<PathBuf>,
    pub selected_db: Option<PathBuf>,
    pub active_conn_url: Option<String>,
    pub conn_input: Option<Entity<Editor>>,
    pub tables: Vec<TableInfo>,
    pub schema_error: Option<String>,
    pub sql_input: Option<Entity<Editor>>,
    pub query_history: Vec<String>,
    pub last_result: Option<QueryResult>,
    pub running: bool,
    pub scanning: bool,
    task: Option<Task<()>>,
    scan_task: Option<Task<()>>,
}

impl KarWorkbench {
    pub(crate) fn refresh_database_explorer_async(&mut self, cx: &mut Context<Self>) {
        let ws = self.effective_workspace_dir();
        self.database.workspace = Some(ws.clone());
        self.database.scanning = true;
        cx.notify();
        self.database.scan_task = Some(cx.spawn(async move |this, cx| {
            let ws_bg = ws.clone();
            let dbs = cx
                .background_spawn(async move { discover_sqlite_files(&ws_bg) })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if wb.database.workspace.as_deref() != Some(ws.as_path()) {
                    return;
                }
                let next_selected = wb
                    .database
                    .selected_db
                    .clone()
                    .filter(|p| dbs.contains(p))
                    .or_else(|| dbs.first().cloned());
                wb.database.discovered_dbs = dbs;
                wb.database.selected_db = next_selected.clone();
                wb.database.scanning = false;
                if let Some(rel) = next_selected {
                    wb.load_database_schema(ws.join(rel), cx);
                } else {
                    wb.database.tables.clear();
                    wb.database.schema_error = None;
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn select_database_file(&mut self, rel: PathBuf, cx: &mut Context<Self>) {
        let abs = self.effective_workspace_dir().join(&rel);
        self.database.selected_db = Some(rel);
        self.database.active_conn_url = None;
        self.database.last_result = None;
        self.load_database_schema(abs, cx);
        cx.notify();
    }

    pub(crate) fn connect_database_url(&mut self, url: String, cx: &mut Context<Self>) {
        self.database.task = None;
        self.database.running = false;
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            self.database.active_conn_url = None;
            self.database.last_result = None;
            if let Some(rel) = self.database.selected_db.clone() {
                let abs = self.effective_workspace_dir().join(rel);
                self.load_database_schema(abs, cx);
            } else {
                self.database.tables.clear();
                self.database.schema_error = None;
            }
            cx.notify();
            return;
        }
        self.database.active_conn_url = Some(trimmed);
        self.database.tables.clear();
        self.database.schema_error = None;
        self.database.last_result = None;
        cx.notify();
    }

    fn load_database_schema(&mut self, abs_path: PathBuf, cx: &mut Context<Self>) {
        self.database.running = true;
        self.database.task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move { inspect_sqlite_schema(&abs_path) })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.database.running = false;
                match res {
                    Ok(tables) => {
                        wb.database.tables = tables;
                        wb.database.schema_error = None;
                    }
                    Err(err) => {
                        wb.database.tables.clear();
                        wb.database.schema_error = Some(err);
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn run_database_sql(&mut self, sql: String, cx: &mut Context<Self>) {
        let trimmed = sql.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        // Record in query history (most-recent first, deduped, capped at 8).
        self.database.query_history.retain(|q| q != &trimmed);
        self.database.query_history.insert(0, trimmed.clone());
        self.database.query_history.truncate(8);

        if let Some(conn_url) = self.database.active_conn_url.clone() {
            self.database.running = true;
            cx.notify();
            self.database.task = Some(cx.spawn(async move |this, cx| {
                let res = cx
                    .background_spawn(async move { run_connection_query(&conn_url, &trimmed) })
                    .await;
                let _ = this.update(cx, |wb, cx| {
                    wb.database.running = false;
                    wb.database.last_result = Some(res);
                    cx.notify();
                });
            }));
            return;
        }
        let Some(rel) = self.database.selected_db.clone() else {
            return;
        };
        let abs = self.effective_workspace_dir().join(rel);
        self.database.running = true;
        cx.notify();
        self.database.task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move { run_sqlite_query(&abs, &trimmed) })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.database.running = false;
                wb.database.last_result = Some(res);
                cx.notify();
            });
        }));
    }

    fn ensure_database_sql_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        if self.database.conn_input.is_none() {
            let conn_ed = cx.new(|cx| {
                let mut e = Editor::new("Database Connection", InputMode::Single, window, cx);
                e.set_placeholder(loc.pick(
                    "可选连接串: postgres://user@host/db · mysql://… · 本地 SQLite 路径",
                    "Optional connection URL: postgres://… · mysql://… · local SQLite path",
                ));
                e.font_size = FS_META;
                e
            });
            cx.subscribe_in(&conn_ed, window, |this, ed, ev: &EditEvent, _, cx| {
                if matches!(ev, EditEvent::Submitted) {
                    let url = ed.read(cx).value().to_string();
                    this.connect_database_url(url, cx);
                }
            })
            .detach();
            self.database.conn_input = Some(conn_ed);
        }
        if self.database.sql_input.is_some() {
            return;
        }
        let ed = cx.new(|cx| {
            let mut e = Editor::new("SQL Query", InputMode::Single, window, cx);
            e.set_placeholder(loc.pick(
                "输入 SQL 查询（例如 SELECT * FROM table LIMIT 50;）后按回车执行",
                "Enter SQL query (e.g. SELECT * FROM table LIMIT 50;) and press Enter",
            ));
            e.font_size = FS_META;
            e
        });
        cx.subscribe_in(&ed, window, |this, ed, ev: &EditEvent, _, cx| {
            if matches!(ev, EditEvent::Submitted) {
                let sql = ed.read(cx).value().to_string();
                this.run_database_sql(sql, cx);
            }
        })
        .detach();
        self.database.sql_input = Some(ed);
    }

    pub(crate) fn render_database_panel(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_database_sql_input(window, cx);
        let ws = self.effective_workspace_dir();
        if self.database.workspace.as_ref() != Some(&ws) {
            self.refresh_database_explorer_async(cx);
        }
        let loc = self.ui_locale;
        let header = div()
            .h(px(34.))
            .px(px(10.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.tray)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(pro_icon(ProIcon::Database, 13., s.primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(FS_META))
                            .text_color(s.ink)
                            .child(loc.pick(
                                "数据库浏览器 (SQLite / Postgres / MySQL)",
                                "Database Explorer (SQLite / Postgres / MySQL)",
                            )),
                    ),
            )
            .child(
                soft_button_sm(
                    "db-refresh",
                    if self.database.scanning {
                        loc.pick("扫描中…", "Scanning…")
                    } else {
                        loc.pick("扫描数据库", "Scan DBs")
                    },
                    s,
                )
                .flex_none()
                .disabled(self.database.scanning)
                .on_press(cx, |wb, _, cx| wb.refresh_database_explorer_async(cx)),
            );

        let mut body = div()
            .id("kde-database-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.));

        // Custom Connection URL bar (PostgreSQL / MySQL / external SQLite)
        if let Some(conn_ed) = self.database.conn_input.clone() {
            let conn_ref = conn_ed.clone();
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(26.))
                            .px(px(7.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(if self.database.active_conn_url.is_some() {
                                s.primary.opacity(0.6)
                            } else {
                                s.line_soft
                            })
                            .bg(s.card)
                            .flex()
                            .items_center()
                            .child(div().flex_1().min_w_0().h_full().child(conn_ed)),
                    )
                    .child(
                        soft_button_sm("db-connect-url", loc.pick("连接", "Connect"), s)
                            .on_press(cx, move |wb, _, cx| {
                                let url = conn_ref.read(cx).value().to_string();
                                wb.connect_database_url(url, cx);
                            }),
                    ),
            );
        }

        let has_target = !self.database.discovered_dbs.is_empty()
            || self.database.active_conn_url.is_some();

        if !has_target {
            body = body.child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "当前工作区未发现 .db / .sqlite / .sqlite3 文件；也可在上方输入 postgres:// 或 mysql:// 连接串。",
                        "No local .db / .sqlite files found — or enter a postgres:// or mysql:// connection URL above.",
                    )),
            );
        } else {
            // DB file pills + active URL badge
            let mut db_row = div().flex().items_center().flex_wrap().gap(px(4.));
            for (idx, rel) in self.database.discovered_dbs.iter().enumerate() {
                let selected = self.database.active_conn_url.is_none()
                    && self.database.selected_db.as_ref() == Some(rel);
                let rel_cl = rel.clone();
                db_row = db_row.child(
                    soft_button_sm(("db-file", idx), rel.display().to_string(), s)
                        .lit(selected)
                        .on_press(cx, move |wb, _, cx| wb.select_database_file(rel_cl.clone(), cx)),
                );
            }
            if let Some(ref url) = self.database.active_conn_url {
                db_row = db_row.child(
                    div()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(s.primary.opacity(0.15))
                        .text_size(px(10.5))
                        .font_family(mono_font(cx))
                        .text_color(s.primary)
                        .child(format!("URL: {}", url.chars().take(42).collect::<String>())),
                );
            }
            body = body.child(db_row);

            if let Some(err) = &self.database.schema_error {
                body = body.child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.pro.red_ink)
                        .child(err.clone()),
                );
            }

            // Tables browser
            if !self.database.tables.is_empty() {
                let mut tables_col = div().flex().flex_col().gap(px(4.));
                for (t_idx, table) in self.database.tables.iter().enumerate() {
                    let tname = table.name.clone();
                    let col_summary: String = table
                        .columns
                        .iter()
                        .map(|c| {
                            if c.is_pk {
                                format!("{}* {}", c.name, c.data_type)
                            } else {
                                format!("{} {}", c.name, c.data_type)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    tables_col = tables_col.child(
                        Tactile::ghost(("db-table-row", t_idx), s)
                            .w_full()
                            .h(px(26.))
                            .px(px(7.))
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .min_w_0()
                                    .child(pro_icon(ProIcon::List, 11.5, s.primary))
                                    .child(
                                        div()
                                            .font_family(mono_font(cx))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_size(px(11.5))
                                            .text_color(s.ink)
                                            .child(table.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .text_color(s.muted)
                                            .child(col_summary),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(mono_font(cx))
                                    .text_size(px(10.5))
                                    .text_color(s.muted)
                                    .child(
                                        table
                                            .row_count
                                            .map(|n| format!("{n} rows"))
                                            .unwrap_or_default(),
                                    ),
                            )
                            .on_press(cx, move |wb, window, cx| {
                                let safe = tname.replace('"', "\"\"");
                                let sql = format!("SELECT * FROM \"{safe}\" LIMIT 50;");
                                if let Some(ed) = wb.database.sql_input.clone() {
                                    ed.update(cx, |e, cx| e.set_value(sql.clone(), window, cx));
                                }
                                wb.run_database_sql(sql, cx);
                            }),
                    );
                }
                body = body.child(tables_col);
            }

            // Interactive SQL bar
            if let Some(ed) = self.database.sql_input.clone() {
                let ed_ref = ed.clone();
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(28.))
                                .px(px(8.))
                                .rounded(px(5.))
                                .border_1()
                                .border_color(s.line_soft)
                                .bg(s.card)
                                .flex()
                                .items_center()
                                .child(div().flex_1().min_w_0().h_full().child(ed)),
                        )
                        .child(
                            soft_button_sm("db-run-sql", loc.pick("执行 SQL", "Run SQL"), s)
                                .disabled(self.database.running)
                                .on_press(cx, move |wb, _, cx| {
                                    let sql = ed_ref.read(cx).value().to_string();
                                    wb.run_database_sql(sql, cx);
                                }),
                        ),
                );
            }

            // Query History pills (click to re-run)
            if !self.database.query_history.is_empty() {
                let mut hist_row = div().flex().items_center().flex_wrap().gap(px(4.));
                for (h_ix, q) in self.database.query_history.iter().take(5).enumerate() {
                    let q_run = q.clone();
                    let label: String = q.chars().take(34).collect();
                    hist_row = hist_row.child(
                        soft_button_sm(("db-hist", h_ix), label, s)
                            .on_press(cx, move |wb, window, cx| {
                                if let Some(ed) = wb.database.sql_input.clone() {
                                    ed.update(cx, |e, cx| e.set_value(q_run.clone(), window, cx));
                                }
                                wb.run_database_sql(q_run.clone(), cx);
                            }),
                    );
                }
                body = body.child(hist_row);
            }

            // Tabular result grid + Copy CSV / Copy JSON
            if let Some(res) = self.database.last_result.clone() {
                if let Some(err) = &res.error {
                    body = body.child(
                        div()
                            .p(px(7.))
                            .rounded(px(5.))
                            .bg(s.pro.red_soft)
                            .text_size(px(11.5))
                            .text_color(s.pro.red_ink)
                            .child(err.clone()),
                    );
                } else if res.columns.is_empty() {
                    body = body.child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.pro.green_ink)
                            .child(loc.pick("查询已执行（0 行返回）。", "Query executed (0 rows returned).")),
                    );
                } else {
                    let res_csv = res.clone();
                    let res_json = res.clone();
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(s.muted)
                                    .child(format!(
                                        "{} rows × {} cols",
                                        res.rows.len(),
                                        res.columns.len()
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        soft_button_sm(
                                            "db-copy-csv",
                                            loc.pick("复制 CSV", "Copy CSV"),
                                            s,
                                        )
                                        .on_press(cx, move |wb, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                res_csv.to_csv(),
                                            ));
                                            wb.notify_toast(
                                                wb.ui_locale.pick("已复制 CSV 结果", "Copied CSV results"),
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(
                                        soft_button_sm(
                                            "db-copy-json",
                                            loc.pick("复制 JSON", "Copy JSON"),
                                            s,
                                        )
                                        .on_press(cx, move |wb, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                res_json.to_json(),
                                            ));
                                            wb.notify_toast(
                                                wb.ui_locale.pick("已复制 JSON 结果", "Copied JSON results"),
                                                cx,
                                            );
                                        }),
                                    ),
                            ),
                    );
                    let mut tbl = div()
                        .id("db-result-table-scroll")
                        .w_full()
                        .min_w_0()
                        .overflow_x_scroll()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(s.line_soft)
                        .bg(s.card)
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(3.));
                    let mut hdr = div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pb(px(3.))
                        .border_b_1()
                        .border_color(s.line_soft);
                    for col in &res.columns {
                        hdr = hdr.child(
                            div()
                                .flex_1()
                                .min_w(px(88.))
                                .truncate()
                                .font_family(mono_font(cx))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(11.))
                                .text_color(s.primary)
                                .child(col.clone()),
                        );
                    }
                    tbl = tbl.child(hdr);
                    for row in res.rows.iter().take(60) {
                        let mut rdiv = div().flex().items_center().gap(px(8.));
                        for cell in row {
                            rdiv = rdiv.child(
                                div()
                                    .flex_1()
                                    .min_w(px(88.))
                                    .truncate()
                                    .font_family(mono_font(cx))
                                    .text_size(px(11.))
                                    .text_color(s.ink)
                                    .child(cell.clone()),
                            );
                        }
                        tbl = tbl.child(rdiv);
                    }
                    if res.rows.len() > 60 {
                        tbl = tbl.child(
                            div()
                                .pt(px(4.))
                                .text_size(px(10.5))
                                .text_color(s.muted)
                                .child(match loc {
                                    crate::ui_primitives::UiLocale::Zh => format!(
                                        "仅显示前 60 行（共 {} 行；可使用「复制 CSV / JSON」导出全部）",
                                        res.rows.len()
                                    ),
                                    crate::ui_primitives::UiLocale::En => format!(
                                        "Showing first 60 of {} rows (use Copy CSV / JSON for all rows)",
                                        res.rows.len()
                                    ),
                                }),
                        );
                    }
                    body = body.child(tbl);
                }
            }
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
