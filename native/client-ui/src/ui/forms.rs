//! Questions an agent asks in a conversation (matching apps/web/src/components/PendingForms.tsx).

use super::TavcodeApp;
use crate::protocol::{Thread, ThreadEvent};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::ThemeTokens;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FontWeight, SharedString, Window, div, prelude::*, px, svg,
};
use serde::Deserialize;
use serde_json::{Number, Value};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct FormState {
    /// What was picked or typed, by request and field. Numbers stay as typed until they are sent.
    values: HashMap<String, HashMap<String, Value>>,
    inputs: HashMap<(String, String), Entity<TextInput>>,
    notes_open: HashSet<(String, String)>,
    pub busy: HashSet<String>,
}

impl FormState {
    pub fn forget(&mut self, request_id: &str) {
        self.values.remove(request_id);
        self.inputs.retain(|(id, _), _| id != request_id);
        self.notes_open.retain(|(id, _)| id != request_id);
        self.busy.remove(request_id);
    }

    pub fn inputs(&self) -> impl Iterator<Item = &Entity<TextInput>> {
        self.inputs.values()
    }

    fn set(&mut self, request_id: &str, field: &str, value: Value) {
        self.values.entry(request_id.to_owned()).or_default().insert(field.to_owned(), value);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum FieldType {
    #[default]
    String,
    Boolean,
    Number,
    Integer,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FieldOption {
    value: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

impl FieldOption {
    /// Codex appends this fallback for clients without a free-text answer.
    fn is_other(&self) -> bool {
        self.value == "None of the above"
            && self.description.as_deref() == Some("Provide a different answer in the note field.")
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Field {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<FieldType>,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    default_value: Option<Value>,
    #[serde(default)]
    minimum: Option<f64>,
    #[serde(default)]
    maximum: Option<f64>,
    #[serde(default)]
    options: Vec<FieldOption>,
}

impl Field {
    fn kind(&self) -> FieldType {
        self.kind.unwrap_or_default()
    }

    fn is_number(&self) -> bool {
        matches!(self.kind(), FieldType::Number | FieldType::Integer)
    }

    fn is_note(&self) -> bool {
        self.kind() == FieldType::String
            && !self.required
            && self.options.is_empty()
            && self.id.ends_with("_note")
    }

    fn is_typed(&self) -> bool {
        self.is_number() || (self.kind() == FieldType::String && self.options.is_empty())
    }

    fn initial(&self) -> Option<Value> {
        match (&self.default_value, self.kind()) {
            (Some(Value::Number(n)), _) if self.is_number() => Some(Value::String(n.to_string())),
            (Some(value), _) => Some(value.clone()),
            (None, FieldType::Boolean) => Some(Value::Bool(false)),
            (None, _) => None,
        }
    }

    /// The answer to send: `None` when there is none yet, an error when it cannot be sent.
    fn answer(&self, value: Option<&Value>) -> Result<Option<Value>, String> {
        let text = match value {
            None => return Ok(None),
            Some(Value::String(text)) if text.trim().is_empty() => return Ok(None),
            Some(Value::String(text)) => text,
            Some(other) => return Ok(Some(other.clone())),
        };
        if !self.is_number() {
            return Ok(Some(Value::String(text.clone())));
        }
        let number = if self.kind() == FieldType::Integer {
            text.trim().parse::<i64>().map(Number::from).map_err(|_| "請輸入整數")?
        } else {
            text.trim().parse::<f64>().ok().and_then(Number::from_f64).ok_or("請輸入數字")?
        };
        let size = number.as_f64().unwrap_or_default();
        if self.minimum.is_some_and(|min| size < min) || self.maximum.is_some_and(|max| size > max) {
            return Err(match (self.minimum, self.maximum) {
                (Some(min), Some(max)) => format!("請輸入 {min} 到 {max} 之間的數字"),
                (Some(min), None) => format!("不能小於 {min}"),
                (_, max) => format!("不能大於 {}", max.unwrap_or_default()),
            });
        }
        Ok(Some(Value::Number(number)))
    }
}

fn request_id(event: &ThreadEvent) -> String {
    event.payload.get("requestId").and_then(Value::as_str).unwrap_or(&event.id).to_owned()
}

fn fields_of(event: &ThreadEvent) -> Vec<Field> {
    let fields = event.payload.get("fields").and_then(Value::as_array);
    fields
        .into_iter()
        .flatten()
        .filter_map(|field| serde_json::from_value(field.clone()).ok())
        .collect()
}

/// Everything to send, or `None` while a required answer is missing or one is not valid.
fn answers(fields: &[Field], values: &HashMap<String, Value>) -> Option<HashMap<String, Value>> {
    let mut content = HashMap::new();
    for field in fields {
        match field.answer(values.get(&field.id)).ok()? {
            Some(answer) => drop(content.insert(field.id.clone(), answer)),
            None if field.required => return None,
            None => {}
        }
    }
    (!content.is_empty()).then_some(content)
}

impl TavcodeApp {
    /// Fills in the defaults and creates the text fields of forms seen for the first time.
    pub(super) fn prepare_forms(&mut self, forms: &[ThreadEvent], cx: &mut Context<Self>) {
        for event in forms {
            let request = request_id(event);
            if self.timeline_state.forms.values.contains_key(&request) {
                continue;
            }
            let mut values = HashMap::new();
            for field in fields_of(event) {
                let initial = field.initial();
                if field.is_typed() {
                    let text = initial.as_ref().and_then(Value::as_str).unwrap_or_default().to_owned();
                    let input = self.new_form_input(&request, &field, text, cx);
                    self.timeline_state.forms.inputs.insert((request.clone(), field.id.clone()), input);
                }
                if let Some(value) = initial {
                    values.insert(field.id, value);
                }
            }
            self.timeline_state.forms.values.insert(request, values);
        }
    }

    fn new_form_input(
        &self,
        request: &str,
        field: &Field,
        text: String,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let hint = if field.is_note() { "補充選項，或直接寫下你的回答" } else { "輸入回答" };
        let multiline = !field.is_number();
        let input = cx.new(|cx| {
            let input = TextInput::new(cx, hint, multiline);
            if multiline { input.with_plain_enter() } else { input }
        });
        let mut selection: gpui::Hsla = self.theme.accent.into();
        selection.a = 0.25;
        input.update(cx, |input, cx| {
            input.set_colors(self.theme.text, self.theme.placeholder, self.theme.accent, selection);
            input.set_text(text, cx);
        });
        let (request, id) = (request.to_owned(), field.id.clone());
        cx.subscribe(&input, move |this, _, event: &TextInputEvent, cx| {
            if let TextInputEvent::Changed(text) = event {
                this.timeline_state.forms.set(&request, &id, Value::String(text.clone()));
                cx.notify();
            }
        })
        .detach();
        input
    }
}

pub(super) fn render_pending_forms(
    app: &TavcodeApp,
    thread: &Thread,
    forms: &[ThreadEvent],
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    div()
        .w_full()
        .mt(px(12.0))
        .rounded(px(t.radius(20.0)))
        .border_1()
        .border_color(t.border)
        .bg(t.canvas)
        .text_size(px(14.0))
        .flex()
        .flex_col()
        .overflow_hidden()
        .children(forms.iter().enumerate().map(|(index, event)| {
            render_form(app, thread, event, t, cx)
                .when(index > 0, |s| s.border_t_1().border_color(t.border))
        }))
        .into_any_element()
}

fn reply(
    thread: &Thread,
    request: &str,
    action: &'static str,
    content: Option<HashMap<String, Value>>,
    cx: &mut Context<TavcodeApp>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let (tid, env, rid) = (thread.id.clone(), thread.environment_id.clone(), request.to_owned());
    cx.listener(move |this, _, _, cx| {
        this.submit_form_reply(tid.clone(), env.clone(), rid.clone(), action, content.clone(), cx);
    })
}

fn render_form(
    app: &TavcodeApp,
    thread: &Thread,
    event: &ThreadEvent,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> gpui::Div {
    let request = request_id(event);
    let fields = fields_of(event);
    let empty = HashMap::new();
    let values = app.timeline_state.forms.values.get(&request).unwrap_or(&empty);
    let busy = app.timeline_state.forms.busy.contains(&request);
    let content = answers(&fields, values).filter(|_| !busy);

    let quiet = |action: &'static str, label: &'static str, cx: &mut Context<TavcodeApp>| {
        div()
            .id(SharedString::from(format!("form-{action}-{request}")))
            .px(px(16.0))
            .py(px(8.0))
            .rounded(px(t.radius(20.0)))
            .text_color(t.text_muted)
            .when(busy, |s| s.opacity(0.45))
            .when(!busy, |s| {
                s.cursor_pointer().hover(|s| s.bg(t.hover_overlay())).on_click(reply(thread, &request, action, None, cx))
            })
            .child(label)
    };
    let send = div()
        .id(SharedString::from(format!("form-accept-{request}")))
        .px(px(16.0))
        .py(px(8.0))
        .rounded(px(t.radius(20.0)))
        .bg(t.accent)
        .text_color(t.accent_foreground)
        .map(|s| match content {
            Some(content) => s.cursor_pointer().on_click(reply(thread, &request, "accept", Some(content), cx)),
            None => s.opacity(0.45),
        })
        .child(if busy { "送出中…" } else { "送出回答" });

    div()
        .flex()
        .flex_col()
        .child(
            div().px(px(12.0)).pt(px(14.0)).flex().flex_col().gap(px(8.0)).children(
                fields.iter().map(|field| render_field(app, &request, field, &fields, values, t, cx)),
            ),
        )
        .child(
            div()
                .px(px(12.0))
                .pt(px(6.0))
                .pb(px(10.0))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(quiet("decline", "婉拒", cx))
                .child(quiet("cancel", "取消", cx))
                .child(send),
        )
}

fn render_field(
    app: &TavcodeApp,
    request: &str,
    field: &Field,
    fields: &[Field],
    values: &HashMap<String, Value>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let value = values.get(&field.id);
    if field.kind() == FieldType::Boolean {
        let checked = value.and_then(Value::as_bool).unwrap_or(false);
        return render_choice(
            request, field, "yes", &field.title, field.description.as_deref(), checked,
            Value::Bool(!checked), t, cx,
        );
    }

    let input = app
        .timeline_state
        .forms
        .inputs
        .get(&(request.to_owned(), field.id.clone()))
        .map(|input| {
            div()
                .w_full()
                .when(!field.is_number(), |s| s.min_h(px(58.0)))
                .px(px(12.0))
                .py(px(9.0))
                .mb(px(4.0))
                .rounded(px(t.radius(12.0)))
                .bg(t.muted)
                .child(input.clone())
        });

    if field.is_note() {
        let key = (request.to_owned(), field.id.clone());
        let open = app.timeline_state.forms.notes_open.contains(&key);
        let filled = value.and_then(Value::as_str).is_some_and(|text| !text.trim().is_empty());
        let focus = app.timeline_state.forms.inputs.get(&key).cloned();
        return div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(SharedString::from(format!("form-note-{request}-{}", field.id)))
                    .px(px(4.0))
                    .py(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(13.0))
                    .text_color(t.text_muted)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let open = &mut this.timeline_state.forms.notes_open;
                        if !open.remove(&key) {
                            open.insert(key.clone());
                            if let Some(input) = &focus {
                                let handle = gpui::Focusable::focus_handle(input.read(cx), cx);
                                window.focus(&handle, cx);
                            }
                        }
                        cx.notify();
                    }))
                    .child(
                        svg()
                            .path(crate::icons::svg_path("icons/message-square-plus.svg"))
                            .size(px(15.0))
                            .text_color(t.text_muted),
                    )
                    .child(if filled { "編輯補充" } else { "補充或自訂回答" }),
            )
            .when(open, |s| s.children(input))
            .into_any_element();
    }

    let note_id = format!("{}_note", field.id);
    let has_note = fields.iter().any(|other| other.id == note_id);
    let picked = value.and_then(Value::as_str);
    let options = field
        .options
        .iter()
        .filter(|option| !(option.is_other() && has_note && !field.required))
        .map(|option| {
            let label = option.label.as_deref().unwrap_or(&option.value);
            let (label, description) = if option.is_other() {
                ("其他", None)
            } else {
                (label, option.description.as_deref())
            };
            render_choice(
                request, field, &option.value, label, description,
                picked == Some(option.value.as_str()), Value::String(option.value.clone()), t, cx,
            )
        })
        .collect::<Vec<_>>();
    let problem = field.answer(value).err();
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .px(px(4.0))
                .pb(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(SharedString::from(field.title.clone())),
        )
        .children(options)
        .children(input)
        .children(problem.map(|text| {
            div().px(px(4.0)).pb(px(4.0)).text_size(px(12.5)).text_color(t.error).child(SharedString::from(text))
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_choice(
    request: &str,
    field: &Field,
    key: &str,
    label: &str,
    description: Option<&str>,
    checked: bool,
    next: Value,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let (rid, fid) = (request.to_owned(), field.id.clone());
    div()
        .id(SharedString::from(format!("form-choice-{request}-{}-{key}", field.id)))
        .min_h(px(40.0))
        .px(px(12.0))
        .py(px(8.0))
        .mb(px(4.0))
        .rounded(px(t.radius(12.0)))
        .border_1()
        .border_color(if checked { t.accent } else { t.muted })
        .bg(if checked { t.accent_surface } else { t.muted })
        .text_color(if checked { t.accent_surface_foreground } else { t.text })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.timeline_state.forms.set(&rid, &fid, next.clone());
            cx.notify();
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(SharedString::from(label.to_owned()))
                .children(description.filter(|text| !text.is_empty()).map(|text| {
                    div()
                        .text_size(px(12.5))
                        .text_color(t.text_muted)
                        .child(SharedString::from(text.to_owned()))
                })),
        )
        .when(checked, |s| {
            s.child(
                svg()
                    .path(crate::icons::svg_path("icons/check.svg"))
                    .size(px(16.0))
                    .flex_none()
                    .text_color(t.accent_surface_foreground),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(value: Value) -> Field {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn sends_typed_answers_in_the_type_the_agent_asked_for() {
        let fields = [
            field(json!({ "id": "name", "title": "Name", "required": true, "options": [] })),
            field(json!({ "id": "count", "title": "Count", "type": "integer", "required": false,
                "minimum": 1, "maximum": 5, "options": [] })),
            field(json!({ "id": "ok", "title": "OK", "type": "boolean", "required": false, "options": [] })),
            field(json!({ "id": "name_note", "title": "Note", "required": false, "options": [] })),
        ];
        let mut values: HashMap<_, _> =
            fields.iter().filter_map(|f| Some((f.id.clone(), f.initial()?))).collect();
        assert_eq!(answers(&fields, &values), None, "a required answer is missing");

        values.insert("name".into(), json!("tav"));
        values.insert("count".into(), json!(" 3 "));
        values.insert("name_note".into(), json!("  "));
        let sent = answers(&fields, &values).unwrap();
        assert_eq!(json!(sent), json!({ "name": "tav", "count": 3, "ok": false }));

        for bad in ["9", "2.5", "x"] {
            values.insert("count".into(), json!(bad));
            assert_eq!(answers(&fields, &values), None, "{bad}");
        }
    }

    #[test]
    fn number_defaults_can_be_edited_as_text() {
        let count = field(json!({ "id": "n", "type": "number", "defaultValue": 1.5, "options": [] }));
        assert_eq!(count.initial(), Some(json!("1.5")));
        assert_eq!(count.answer(count.initial().as_ref()), Ok(Some(json!(1.5))));
    }
}
