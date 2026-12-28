import { randomUUID } from "node:crypto";
import type { FormField, FormReply } from "@tavcode/shared";
import type { AcpClient } from "./client.js";

function record(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

// Only accept the text and single-choice schema used by Codex questions.
function fieldsOf(schema: unknown): FormField[] | null {
  if (!record(schema) || schema.type !== "object" || !record(schema.properties)) return null;
  const fields: FormField[] = [];
  for (const [id, field] of Object.entries(schema.properties)) {
    if (!record(field) || field.type !== "string" || field.format === "password") return null;
    const meta = record(field._meta) ? field._meta.codex : undefined;
    if (record(meta) && meta.isSecret) return null;
    const options: FormField["options"] = [];
    if (field.oneOf !== undefined) {
      if (!Array.isArray(field.oneOf) || !field.oneOf.length) return null;
      for (const option of field.oneOf) {
        if (!record(option) || typeof option.const !== "string") return null;
        options.push({ value: option.const, label: String(option.title ?? option.const),
          description: typeof option.description === "string" ? option.description : undefined });
      }
    } else if (field.enum !== undefined) {
      if (!Array.isArray(field.enum) || !field.enum.length) return null;
      for (const value of field.enum) {
        if (typeof value !== "string") return null;
        options.push({ value, label: value });
      }
    }
    fields.push({ id, title: record(meta) && meta.role === "user_note" ? "補充或自訂回答" : String(field.title ?? id),
      required: Array.isArray(schema.required) && schema.required.includes(id), options });
  }
  return fields.length ? fields : null;
}

export class SessionForms {
  private pending = new Map<string, { rpcId: string | number; fields: FormField[]; async: boolean }>();

  constructor(private client: AcpClient, sessionId: () => string,
    private emit: (kind: "form_request" | "form_resolved", payload: Record<string, unknown>) => void) {
    client.on("form_request", (rpcId: string | number, params: Record<string, unknown>) => {
      const fields = fieldsOf(params.requestedSchema);
      if (!fields || params.mode !== "form" || !sessionId() || params.sessionId !== sessionId()) {
        client.respondForm(rpcId, { action: "cancel" });
        return;
      }
      const requestId = randomUUID();
      const meta = record(params._meta) ? params._meta.codex : undefined;
      const async = record(meta) && meta.delivery === "async";
      this.pending.set(requestId, { rpcId, fields, async });
      this.emit("form_request", { requestId, fields, async, message: String(params.message ?? "") });
    });
    client.on("form_cancel", id => {
      for (const [key, form] of this.pending) if (form.rpcId === id) this.resolve(key, "cancel");
    });
    client.on("exit", () => this.cancel());
  }

  answer(reply: FormReply) {
    const form = this.pending.get(reply?.requestId);
    if (!form || !this.client.isRunning) return false;
    const { action, content } = reply;
    if (action === "accept") {
      if (!record(content) || !Object.keys(content).length ||
          Object.keys(content).some(id => !form.fields.some(field => field.id === id))) return false;
      for (const field of form.fields) {
        if (!Object.hasOwn(content, field.id) && !field.required) continue;
        const value = content[field.id];
        if (typeof value !== "string" || !value.trim() ||
            (field.options.length && !field.options.some(o => o.value === value))) return false;
      }
    } else if (action !== "cancel") return false;
    this.client.respondForm(form.rpcId, action === "accept" ? { action, content } : { action });
    this.resolve(reply.requestId, action);
    return true;
  }

  cancel(keepAsync = false) {
    for (const [key, form] of this.pending) {
      if (keepAsync && form.async) continue;
      if (this.client.isRunning) this.client.respondForm(form.rpcId, { action: "cancel" });
      this.resolve(key, "cancel");
    }
  }

  private resolve(requestId: string, action: string) {
    this.pending.delete(requestId);
    this.emit("form_resolved", { requestId, status: action === "accept" ? "submitted" : "cancelled" });
  }
}
