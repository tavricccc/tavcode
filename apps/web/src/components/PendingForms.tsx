import { useState } from "react";
import type { FormField, Thread, ThreadEvent } from "@tavcode/shared";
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
  const [values, setValues] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const content = Object.fromEntries(Object.entries(values).filter(([, value]) => value.trim()));
  async function reply(action: "accept" | "cancel") {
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
      {fields.map(field => (
        <fieldset key={field.id} disabled={busy}>
          <legend>{field.title}</legend>
          {field.options.length ? field.options.map(option => (
            <label key={option.value}>
              <input type="radio" name={field.id} required={field.required}
                checked={values[field.id] === option.value}
                onChange={() => setValues({ ...values, [field.id]: option.value })} />
              <span>{option.label}{option.description && <small>{option.description}</small>}</span>
            </label>
          )) : (
            <textarea rows={1} required={field.required} aria-label={field.title}
              onChange={e => setValues({ ...values, [field.id]: e.target.value })} />
          )}
        </fieldset>
      ))}
      {error && <p role="alert">{error}</p>}
      <button type="button" disabled={busy} onClick={() => void reply("cancel")}>取消</button>
      <button type="submit" disabled={busy || !Object.keys(content).length}>送出回答</button>
    </form>
  );
}
