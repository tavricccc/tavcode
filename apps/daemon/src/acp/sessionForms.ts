import { randomUUID } from "node:crypto";
import type { FormField, FormFieldValue, FormReply } from "@tavcode/shared";
import type { AcpClient } from "./client.js";

function record(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

// Parse standard ACP/MCP elicitation primitive schema (string, boolean, number, integer).
function fieldsOf(schema: unknown): FormField[] | null {
  if (!record(schema) || schema.type !== "object" || !record(schema.properties)) return null;
  const requiredList = Array.isArray(schema.required) ? schema.required : [];
  const fields: FormField[] = [];
  for (const [id, field] of Object.entries(schema.properties)) {
    if (!record(field)) return null;
    const type = field.type;
    if (type !== "string" && type !== "boolean" && type !== "number" && type !== "integer") return null;
    if (type === "string" && field.format === "password") return null;
    const meta = record(field._meta) ? field._meta.codex : undefined;
    if (record(meta) && meta.isSecret) return null;

    const options: FormField["options"] = [];
    if (type === "string") {
      if (field.oneOf !== undefined) {
        if (!Array.isArray(field.oneOf) || !field.oneOf.length) return null;
        for (const option of field.oneOf) {
          if (!record(option) || typeof option.const !== "string") return null;
          options.push({
            value: option.const,
            label: String(option.title ?? option.const),
            description: typeof option.description === "string" ? option.description : undefined,
          });
        }
      } else if (field.enum !== undefined) {
        if (!Array.isArray(field.enum) || !field.enum.length) return null;
        const enumNames = Array.isArray(field.enumNames) ? field.enumNames : [];
        for (let i = 0; i < field.enum.length; i++) {
          const value = field.enum[i];
          if (typeof value !== "string") return null;
          const label = typeof enumNames[i] === "string" ? enumNames[i] : value;
          options.push({ value, label });
        }
      }
    }

    const defaultValue =
      (type === "string" && typeof field.default === "string") ||
      (type === "boolean" && typeof field.default === "boolean") ||
      ((type === "number" || type === "integer") && typeof field.default === "number" && Number.isFinite(field.default))
        ? (field.default as FormFieldValue)
        : undefined;

    fields.push({
      id,
      type,
      title: record(meta) && meta.role === "user_note" ? "補充或自訂回答" : String(field.title ?? id),
      description: typeof field.description === "string" ? field.description : undefined,
      required: requiredList.includes(id),
      defaultValue,
      minimum: typeof field.minimum === "number" ? field.minimum : undefined,
      maximum: typeof field.maximum === "number" ? field.maximum : undefined,
      options,
    });
  }
  return fields.length ? fields : null;
}

function validFieldValue(field: FormField, value: unknown): boolean {
  const type = field.type ?? "string";
  if (type === "boolean") return typeof value === "boolean";
  if (type === "number" || type === "integer") {
    if (typeof value !== "number" || !Number.isFinite(value)) return false;
    if (type === "integer" && !Number.isInteger(value)) return false;
    if (field.minimum !== undefined && value < field.minimum) return false;
    if (field.maximum !== undefined && value > field.maximum) return false;
    return true;
  }
  if (typeof value !== "string" || !value.trim()) return false;
  if (field.options.length && !field.options.some((o) => o.value === value)) return false;
  return true;
}

export class SessionForms {
  private pending = new Map<string, { rpcId: string | number; fields: FormField[]; async: boolean }>();

  constructor(private client: AcpClient, sessionId: () => string,
    private emit: (kind: "form_request" | "form_resolved", payload: Record<string, unknown>) => void) {
    client.on("form_request", (rpcId: string | number, params: Record<string, unknown>) => {
      const mode = params.mode === undefined ? "form" : params.mode;
      const fields = fieldsOf(params.requestedSchema);
      if (!fields || mode !== "form" || !sessionId() || (params.sessionId !== undefined && params.sessionId !== sessionId())) {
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
        if (!validFieldValue(field, content[field.id])) return false;
      }
    } else if (action !== "decline" && action !== "cancel") return false;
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
    const status = action === "accept" ? "submitted" : action === "decline" ? "declined" : "cancelled";
    this.emit("form_resolved", { requestId, status });
  }
}
