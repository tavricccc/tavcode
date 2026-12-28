import { Check, MessageSquarePlus } from "lucide-react";
import { useState } from "react";
import type { FormField, FormFieldValue, Thread, ThreadEvent } from "@tavcode/shared";
import { api } from "../lib/api";
import { appActions, useThreadEvents } from "../store/useAppStore";

export function PendingForms({ thread }: { thread: Thread }) {
  const { events } = useThreadEvents(thread.id);
  const pending = new Map<string, ThreadEvent>();
  for (const event of events) {
    if (event.kind === "form_request") pending.set(String(event.payload.requestId), event);
    if (event.kind === "form_resolved") pending.delete(String(event.payload.requestId));
  }
  return pending.size ? (
    <div className="pending-forms">
      {Array.from(pending, ([id, event]) =>
        <AnswerForm key={id} thread={thread} event={event} requestId={id} />)}
    </div>
  ) : null;
}

function AnswerForm({ thread, event, requestId }: { thread: Thread; event: ThreadEvent; requestId: string }) {
  const fields = event.payload.fields as FormField[];
  const [values, setValues] = useState<Record<string, FormFieldValue>>(() => {
    const init: Record<string, FormFieldValue> = {};
    for (const field of fields) {
      if (field.defaultValue !== undefined) init[field.id] = field.defaultValue;
      else if (field.type === "boolean") init[field.id] = false;
    }
    return init;
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const content: Record<string, FormFieldValue> = {};
  for (const field of fields) {
    const val = values[field.id];
    if (val === undefined) continue;
    if (typeof val === "string") {
      if (val.trim()) content[field.id] = val;
    } else if (typeof val === "boolean" || (typeof val === "number" && Number.isFinite(val))) {
      content[field.id] = val;
    }
  }
  async function reply(action: "accept" | "decline" | "cancel") {
    setBusy(true);
    try {
      await api.answerForm(thread.id, { requestId, action, content: action === "accept" ? content : undefined },
        appActions.getPeerBaseUrl(thread.environmentId));
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }
  return (
    <form onSubmit={e => { e.preventDefault(); void reply("accept"); }}>
      <div className="answer-body">
        {fields.map(field => {
          const fieldType = field.type ?? "string";
          if (fieldType === "boolean") {
            return (
              <fieldset key={field.id} disabled={busy}>
                <label>
                  <input
                    type="checkbox"
                    checked={Boolean(values[field.id])}
                    onChange={(e) => setValues({ ...values, [field.id]: e.target.checked })}
                  />
                  <span>
                    {field.title}
                    {field.description && <small>{field.description}</small>}
                  </span>
                </label>
              </fieldset>
            );
          }
          if (fieldType === "number" || fieldType === "integer") {
            const numVal = values[field.id];
            return (
              <fieldset key={field.id} disabled={busy}>
                <legend>{field.title}</legend>
                <input
                  type="number"
                  step={fieldType === "integer" ? 1 : "any"}
                  min={field.minimum}
                  max={field.maximum}
                  required={field.required}
                  aria-label={field.title}
                  className="md-input"
                  value={typeof numVal === "number" ? String(numVal) : ""}
                  onChange={(e) => {
                    const next = { ...values };
                    const raw = e.target.value.trim();
                    if (!raw) delete next[field.id];
                    else {
                      const parsed = fieldType === "integer" ? parseInt(raw, 10) : Number(raw);
                      if (Number.isFinite(parsed)) next[field.id] = parsed;
                    }
                    setValues(next);
                  }}
                />
              </fieldset>
            );
          }
          const strVal = typeof values[field.id] === "string" ? String(values[field.id]) : "";
          const isNote = !field.required && !field.options.length && field.id.endsWith("_note");
          const hasNote = fields.some(f => f.id === field.id + "_note");
          const input = (
            <textarea rows={2} required={field.required} aria-label={field.title}
              disabled={busy} value={strVal} placeholder={isNote ? "補充選項，或直接寫下你的回答" : "輸入回答"}
              onChange={e => setValues({ ...values, [field.id]: e.target.value })} />
          );
          if (isNote) return (
            <details key={field.id}>
              <summary><MessageSquarePlus size={15} />{strVal.trim() ? "編輯補充" : "補充或自訂回答"}</summary>
              {input}
            </details>
          );
          return (
            <fieldset key={field.id} disabled={busy}>
              <legend>{field.title}</legend>
              {field.options.length ? field.options.map(option => {
                // Codex appends this fallback for clients without a free-text answer.
                const other = option.value === "None of the above" &&
                  option.description === "Provide a different answer in the note field.";
                if (other && hasNote && !field.required) return null;
                return (
                  <label key={option.value}>
                    <input type="radio" name={field.id} required={field.required}
                      checked={values[field.id] === option.value}
                      onChange={() => setValues({ ...values, [field.id]: option.value })} />
                    <span>{other ? "其他" : option.label}
                      {!other && option.description && <small>{option.description}</small>}
                    </span>
                    <Check size={16} aria-hidden="true" />
                  </label>
                );
              }) : input}
            </fieldset>
          );
        })}
        {error && <p role="alert">{error}</p>}
      </div>
      <div className="answer-actions">
        <button type="button" disabled={busy} onClick={() => void reply("decline")}>婉拒</button>
        <button type="button" disabled={busy} onClick={() => void reply("cancel")}>取消</button>
        <button type="submit" disabled={busy || !Object.keys(content).length}>{busy ? "送出中…" : "送出回答"}</button>
      </div>
    </form>
  );
}
