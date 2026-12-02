//! Field values belong to the specific request that owns them.
use super::decision_question;
use crate::{
    ui_motion::{Tactile, text_button},
    ui_primitives::{
        FS_CONTROL, FS_META, FS_UI, R_CTRL, StudioPalette, UiLocale, grok_amber,
        grok_amber_border,
    },
    workbench::KarWorkbench,
};
use gpui::{prelude::*, *};
use kar::{FieldKind, PendingRequest, QuestionField, QuestionForm, QuestionReply};
use kui::primitives::editor::{EditEvent, Editor, InputMode};
use serde_json::{Map, Value};

pub(crate) struct QuestionDraft {
    choices: Vec<Option<Value>>,
    editors: Vec<Option<Entity<Editor>>>,
    _events: Vec<Subscription>,
}

impl QuestionDraft {
    fn new(
        form: &QuestionForm,
        loc: UiLocale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut editors = Vec::new();
        let mut subscriptions = Vec::new();
        for field in &form.fields {
            let needs_editor = match field.kind {
                FieldKind::Boolean => false,
                FieldKind::Select | FieldKind::MultiSelect => {
                    field.allow_other || field.options.is_empty()
                }
                _ => true,
            };
            let editor = needs_editor.then(|| {
                let mode = if field.secret {
                    InputMode::Password
                } else if matches!(field.kind, FieldKind::Editor | FieldKind::MultiSelect) {
                    InputMode::Multi
                } else {
                    InputMode::Single
                };
                let handle = cx.new(|cx| {
                    let mut e = Editor::new(field.label.clone(), mode, window, cx);
                    e.font_size = FS_UI;
                    let placeholder = match field.kind {
                        FieldKind::Select => loc.pick("其他回答", "Other answer"),
                        FieldKind::MultiSelect => {
                            loc.pick("其他回答，每行一项", "Other answers, one per line")
                        }
                        FieldKind::Number | FieldKind::Integer => {
                            loc.pick("输入数字", "Enter a number")
                        }
                        _ => loc.pick("输入回答", "Enter your answer"),
                    };
                    e.set_placeholder(placeholder);
                    if let Some(value) = &field.default {
                        if !matches!(field.kind, FieldKind::Select | FieldKind::MultiSelect) {
                            let initial = value
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| value.to_string());
                            e.set_value(initial, window, cx);
                        }
                    }
                    e
                });
                subscriptions.push(cx.subscribe(&handle, |_, _, ev: &EditEvent, cx| {
                    if *ev == EditEvent::Changed {
                        cx.notify();
                    }
                }));
                handle
            });
            editors.push(editor);
        }
        Self {
            choices: form.fields.iter().map(|f| f.default.clone()).collect(),
            editors,
            _events: subscriptions,
        }
    }

    fn answers(&self, fields: &[QuestionField], cx: &App) -> Option<Map<String, Value>> {
        let mut values = Map::new();
        for (i, f) in fields.iter().enumerate() {
            let input = self.editors[i].as_ref().map(|e| e.read(cx).value());
            if let Some(value) = field_value(f, self.choices[i].as_ref(), input).ok()? {
                values.insert(f.id.clone(), value);
            }
        }
        Some(values)
    }
}

/// Empty optional fields are omitted. Text, numbers, booleans and lists retain their native types.
fn field_value(
    field: &QuestionField,
    choice: Option<&Value>,
    input: Option<&str>,
) -> Result<Option<Value>, ()> {
    let schema = field.schema.as_ref().unwrap_or(&Value::Null);
    let text = input.unwrap_or("");
    let bounded = |size: usize, min: &str, max: &str| {
        schema[min].as_u64().is_none_or(|v| size as u64 >= v)
            && schema[max].as_u64().is_none_or(|v| size as u64 <= v)
    };
    let value = match field.kind {
        FieldKind::Select if text.trim().is_empty() => choice.cloned(),
        FieldKind::Boolean => choice.cloned(),
        FieldKind::MultiSelect => {
            let mut items = choice
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for item in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
                let item = Value::from(item);
                if !items.contains(&item) {
                    items.push(item);
                }
            }
            if items.is_empty() && choice.is_none() {
                None
            } else {
                if !bounded(items.len(), "minItems", "maxItems") {
                    return Err(());
                }
                Some(items.into())
            }
        }
        _ if text.is_empty() => None,
        FieldKind::Number | FieldKind::Integer => {
            let number = if field.kind == FieldKind::Integer {
                serde_json::Number::from(text.trim().parse::<i64>().map_err(|_| ())?)
            } else {
                serde_json::Number::from_f64(text.trim().parse().map_err(|_| ())?).ok_or(())?
            };
            let n = number.as_f64().ok_or(())?;
            if schema["minimum"].as_f64().is_some_and(|v| n < v)
                || schema["maximum"].as_f64().is_some_and(|v| n > v)
            {
                return Err(());
            }
            Some(number.into())
        }
        _ => {
            if !bounded(text.chars().count(), "minLength", "maxLength") {
                return Err(());
            }
            Some(Value::from(text))
        }
    };
    if value.is_none() && field.required {
        Err(())
    } else {
        Ok(value)
    }
}

impl KarWorkbench {
    pub(super) fn render_question_fields(
        &mut self,
        mut body: Div,
        request: PendingRequest,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let form = request.question_form();
        if let Some(form) = &form {
            if let Some(message) = &form.message {
                body = body.child(decision_question(message.clone(), s));
            }
            if let Some(url) = form.url.as_ref().filter(|url| !url.is_empty()) {
                let url = url.clone();
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(s.muted)
                                .child(url.clone()),
                        )
                        .child(
                            text_button("question-copy-url", loc.pick("复制链接", "Copy link"), s)
                                .on_press(cx, move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                                }),
                        ),
                );
            }
        }
        let confirms_tool = request.method == "mcpServer/elicitation/request"
            && request
                .body
                .pointer("/_meta/codex_approval_kind")
                .and_then(Value::as_str)
                == Some("mcp_tool_call")
            && form
                .as_ref()
                .is_some_and(|f| f.url.is_none() && f.fields.is_empty());
        let decline_label = if confirms_tool {
            loc.pick("拒绝", "Decline")
        } else {
            loc.pick("跳过", "Skip")
        };
        let confirm_label = if confirms_tool {
            loc.pick("允许", "Allow")
        } else if form.as_ref().is_some_and(|f| f.fields.is_empty()) {
            loc.pick("继续", "Continue")
        } else {
            loc.pick("提交答复", "Submit answers")
        };
        let skip = text_button("decision-skip", decline_label, s).on_press(cx, {
            let request = request.clone();
            move |this, _, cx| {
                this.submit_question_answer(request.clone(), QuestionReply::Decline, cx);
            }
        });
        let Some(form) = form else {
            return body.child(skip);
        };
        let draft = if let Some((_, draft)) = self
            .question_draft
            .as_ref()
            .filter(|(cursor, _)| *cursor == request.cursor)
        {
            draft.clone()
        } else {
            let draft = cx.new(|cx| QuestionDraft::new(&form, loc, window, cx));
            cx.observe(&draft, |_, _, cx| cx.notify()).detach();
            self.question_draft = Some((request.cursor.clone(), draft.clone()));
            draft
        };
        let quick = form.fields.len() == 1 && {
            let field = &form.fields[0];
            field.kind == FieldKind::Boolean
                || (field.kind == FieldKind::Select
                    && !field.allow_other
                    && !field.options.is_empty())
        };
        let amber = grok_amber(s.dark);
        let amber_border = grok_amber_border(s.dark);
        let amber_cta_ink: Hsla = if s.dark {
            rgb(0x141414).into()
        } else {
            rgb(0xffffff).into()
        };
        let multi_question = form.fields.len() > 1;
        for (i, field) in form.fields.iter().enumerate() {
            let selected = &draft.read(cx).choices[i];
            let freeform_text = draft.read(cx).editors[i]
                .as_ref()
                .map(|e| e.read(cx).value().trim().to_owned())
                .unwrap_or_default();
            let freeform_active = !freeform_text.is_empty();
            let mut row = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .text_size(s.font_size(FS_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.ink)
                        .when(multi_question, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_color(s.muted)
                                    .child(format!("{}.", i + 1)),
                            )
                        })
                        .child(div().flex_1().min_w_0().child(field.label.clone())),
                )
                .when_some(field.description.clone(), |row, desc| {
                    row.child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(desc),
                    )
                });
            let options: Vec<_> = if field.kind == FieldKind::Boolean {
                vec![
                    (loc.pick("是", "Yes").to_owned(), Value::Bool(true), None),
                    (loc.pick("否", "No").to_owned(), Value::Bool(false), None),
                ]
            } else {
                field
                    .options
                    .iter()
                    .map(|o| {
                        (
                            o.label.clone(),
                            Value::from(o.value.clone()),
                            o.description.clone(),
                        )
                    })
                    .collect()
            };
            let option_count = options.len();
            let has_any_selection = freeform_active
                || selected.as_ref().is_some_and(|v| {
                    v.as_array().map_or(true, |items| !items.is_empty())
                });
            if !options.is_empty() {
                let mut list = div().w_full().flex().flex_col().gap(px(3.));
                for (j, (label, value, description)) in options.into_iter().enumerate() {
                    let description = description.filter(|hint| {
                        !hint.trim().is_empty() && hint.trim() != label.trim()
                    });
                    let is_selected = !(field.kind == FieldKind::Select && freeform_active)
                        && selected.as_ref().is_some_and(|x| {
                            x == &value || x.as_array().is_some_and(|items| items.contains(&value))
                        });
                    let dimmed = has_any_selection && !is_selected;
                    let letter = char::from_u32(('A' as u32) + (j as u32).min(25))
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| (j + 1).to_string());
                    let draft = draft.clone();
                    let kind = field.kind;
                    let request = request.clone();
                    let field_id = field.id.clone();
                    list = list.child(
                        Tactile::ghost(SharedString::from(format!("question-choice-{i}-{j}")), s)
                            .w_full()
                            .max_w_full()
                            .h_auto()
                            .px(px(6.))
                            .py(px(5.))
                            .radius(6.)
                            .gap(px(8.))
                            .items_start()
                            .fills(transparent_black(), s.hover)
                            .text_size(s.font_size(FS_CONTROL))
                            .ink(if dimmed { s.muted } else { s.ink }, s.ink)
                            .lit(is_selected)
                            .aria(label.clone())
                            .child(
                                div()
                                    .flex_none()
                                    .mt(px(1.))
                                    .size(px(19.))
                                    .rounded(px(4.))
                                    .bg(if is_selected { amber } else { transparent_black() })
                                    .border_1()
                                    .border_color(if is_selected { amber } else { s.line_strong })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_selected { amber_cta_ink } else { s.muted })
                                    .child(letter),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if dimmed { s.muted } else { s.ink })
                                            .child(label),
                                    )
                                    .when_some(description, |col, hint| {
                                        col.child(
                                            div()
                                                .text_size(s.font_size(FS_META))
                                                .text_color(s.muted)
                                                .child(hint),
                                        )
                                    }),
                            )
                            .on_press(cx, move |this, win, cx| {
                                if quick {
                                    let mut values = Map::new();
                                    values.insert(field_id.clone(), value.clone());
                                    this.submit_question_answer(
                                        request.clone(),
                                        QuestionReply::Submit { values },
                                        cx,
                                    );
                                } else {
                                    draft.update(cx, |draft, cx| {
                                        if kind == FieldKind::MultiSelect {
                                            let mut items = draft.choices[i]
                                                .take()
                                                .and_then(|v| v.as_array().cloned())
                                                .unwrap_or_default();
                                            if let Some(index) =
                                                items.iter().position(|v| v == &value)
                                            {
                                                items.remove(index);
                                            } else {
                                                items.push(value.clone());
                                            }
                                            draft.choices[i] = Some(items.into());
                                        } else {
                                            draft.choices[i] = Some(value.clone());
                                            if let Some(e) = &draft.editors[i] {
                                                e.update(cx, |e, cx| e.set_value("", win, cx));
                                            }
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    );
                }
                row = row.child(list);
            }
            if let Some(editor) = &draft.read(cx).editors[i] {
                let multi = editor.read(cx).mode == InputMode::Multi;
                if option_count > 0 {
                    let other_letter = char::from_u32(('A' as u32) + (option_count as u32).min(25))
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| (option_count + 1).to_string());
                    row = row.child(
                        div()
                            .w_full()
                            .px(px(6.))
                            .py(px(3.))
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_none()
                                    .mt(px(6.))
                                    .size(px(19.))
                                    .rounded(px(4.))
                                    .bg(if freeform_active {
                                        amber
                                    } else {
                                        transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if freeform_active {
                                        amber
                                    } else {
                                        s.line_strong
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if freeform_active {
                                        amber_cta_ink
                                    } else {
                                        s.muted
                                    })
                                    .child(other_letter),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(if multi { 56. } else { 31. }))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .bg(s.soft)
                                    .border_1()
                                    .border_color(if freeform_active {
                                        amber_border
                                    } else {
                                        s.line_soft
                                    })
                                    .child(editor.clone()),
                            ),
                    );
                } else {
                    row = row.child(
                        div()
                            .w_full()
                            .h(px(if multi { 58. } else { 32. }))
                            .px(px(8.))
                            .rounded(px(R_CTRL))
                            .bg(s.soft)
                            .border_1()
                            .border_color(if freeform_active {
                                amber_border
                            } else {
                                s.line_soft
                            })
                            .child(editor.clone()),
                    );
                }
            }
            body = body.child(row);
        }
        let ready = draft.read(cx).answers(&form.fields, cx).is_some();
        body.child(
            div()
                .w_full()
                .pt(px(2.))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(skip)
                .when(!quick, |d| {
                    d.child(
                        Tactile::ghost("decision-submit", s)
                            .h(px(28.))
                            .px(px(12.))
                            .radius(R_CTRL)
                            .fills(amber, amber.opacity(0.86))
                            .ink(amber_cta_ink, amber_cta_ink)
                            .text_size(s.font_size(FS_CONTROL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .disabled(!ready)
                            .aria(confirm_label)
                            .child(confirm_label)
                            .on_press(cx, move |this, _, cx| {
                                if let Some(values) = draft.read(cx).answers(&form.fields, cx) {
                                    this.submit_question_answer(
                                        request.clone(),
                                        QuestionReply::Submit { values },
                                        cx,
                                    );
                                }
                            }),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::field_value;
    use kar::{FieldKind, QuestionField};
    use serde_json::{Value, json};

    fn field(kind: FieldKind, schema: Value) -> QuestionField {
        QuestionField {
            id: "id".into(),
            label: "Field".into(),
            kind,
            header: None,
            description: None,
            options: Vec::new(),
            required: true,
            allow_other: false,
            secret: false,
            default: None,
            schema: Some(schema),
        }
    }

    #[test]
    fn only_explicit_answers_satisfy_required_fields() {
        let mut selector = field(FieldKind::Select, Value::Null);
        assert!(field_value(&selector, None, None).is_err());
        assert_eq!(
            field_value(&selector, Some(&json!("mint")), None),
            Ok(Some(json!("mint")))
        );
        selector.required = false;
        assert_eq!(field_value(&selector, None, None), Ok(None));
        assert_eq!(
            field_value(
                &field(FieldKind::Boolean, Value::Null),
                Some(&json!(false)),
                None
            ),
            Ok(Some(json!(false)))
        );
    }

    #[test]
    fn validates_provider_limits_and_submits_typed_values() {
        let numeric = field(FieldKind::Integer, json!({"minimum":2,"maximum":4}));
        for invalid in ["", "text", "2.3", "5"] {
            assert!(field_value(&numeric, None, Some(invalid)).is_err());
        }
        assert_eq!(field_value(&numeric, None, Some("3")), Ok(Some(json!(3))));
        let answer = field(FieldKind::Text, json!({"minLength":2}));
        assert!(field_value(&answer, None, Some("文")).is_err());
        assert_eq!(
            field_value(&answer, None, Some("文字")),
            Ok(Some(json!("文字")))
        );
        let list = field(FieldKind::MultiSelect, json!({"minItems":2,"maxItems":3}));
        assert!(field_value(&list, Some(&json!(["one"])), None).is_err());
        assert_eq!(
            field_value(&list, Some(&json!(["one"])), Some("two\none")),
            Ok(Some(json!(["one", "two"])))
        );
    }
}
