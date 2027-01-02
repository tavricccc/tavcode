import type { ProviderModelInfo, ThinkingLevel, RuntimeMode } from "@tavcode/shared";
import type { AcpClient } from "./client.js";

interface Choice { value: string; name: string }
interface SelectOption {
  id: string;
  category?: string;
  currentValue?: string;
  options?: (Choice | { group: string; name: string; options: Choice[] })[];
}
interface Capabilities {
  configOptions?: SelectOption[];
  models?: {
    currentModelId?: string;
    availableModels?: { modelId: string; name: string }[];
  };
  modes?: { currentModeId?: string; availableModes?: { id: string }[] };
}
export function sessionOptions(raw: Capabilities) {
  const config = (Array.isArray(raw.configOptions) ? raw.configOptions : [])
    .filter(o => o && typeof o.id === "string" && Array.isArray(o.options))
    .map(o => ({
      ...o,
      options: o.options!.flatMap(item => {
        if (!item || typeof item !== "object") return [];
        if ("options" in item) return Array.isArray(item.options) ? item.options : [];
        return [item];
      })
        .filter(item => typeof item?.value === "string" && item.value.length > 0),
    }));
  const mode = config.find((o) => o.category === "mode") ?? config.find((o) => o.id === "mode");
  const model = config.find((o) => o.category === "model") ?? config.find((o) => o.id === "model");
  const effort =
    config.find((o) => o.category === "thought_level") ??
    config.find((o) => /thought_level|thinking|reasoning|effort/.test(o.id));
  const levels = effort?.options
    ?.map((o) => o.value)
    .filter((v): v is ThinkingLevel => ["low", "medium", "high", "xhigh", "max"].includes(v));
  const models: ProviderModelInfo[] = (
    model?.options?.filter((o) => o.value).map((o) => ({ id: o.value, label: o.name })) ??
    (Array.isArray(raw.models?.availableModels) ? raw.models.availableModels : [])
      .filter(o => typeof o?.modelId === "string" && o.modelId)
      .map(o => ({ id: o.modelId, label: o.name }))
  ).map((m) => ({
    ...m,
    thinkingLevels: levels,
    defaultThinkingLevel: levels?.find((v) => v === effort?.currentValue),
  }));
  return {
    models,
    model,
    mode,
    effort,
    legacyModels: raw.models,
    current: model?.currentValue ?? raw.models?.currentModelId,
    modes: raw.modes,
  };
}

export function applyConfigOptions(options: ReturnType<typeof sessionOptions>, configOptions: SelectOption[]) {
  Object.assign(options, sessionOptions({ configOptions, models: options.legacyModels, modes: options.modes }));
}

export async function configure(
  client: AcpClient,
  sessionId: string,
  options: ReturnType<typeof sessionOptions>,
  id: string,
  level: ThinkingLevel,
  access: RuntimeMode,
) {
  const set = async (configId: string, value: string) => {
    const response = (await client.request(
      "session/set_config_option",
      { sessionId, configId, value },
      15000,
    )) as Capabilities;
    if (Array.isArray(response?.configOptions)) applyConfigOptions(options, response.configOptions);
    else {
      const selected = [options.model, options.mode, options.effort].find(o => o?.id === configId);
      if (selected) selected.currentValue = value;
      if (selected && selected === options.model) options.current = value;
    }
  };
  if (id && id !== options.current && (id !== "default" || options.models.some((m) => m.id === id))) {
    if (options.model) {
      await set(options.model.id, id);
    } else if (options.legacyModels) {
      await client.sessionSetModel(sessionId, id);
      options.current = id;
    }
  }
  if (
    options.effort &&
    options.effort.currentValue !== level &&
    options.effort.options?.some((o) => o.value === level)
  )
    await set(options.effort.id, level);
  const choices = {
    "approval-required": ["read-only", "default"],
    "auto-accept-edits": ["acceptEdits", "accept-edits", "workspace-write", "auto"],
    auto: ["auto", "agent", "default"],
    "full-access": ["full-access", "agent-full-access", "bypassPermissions", "auto"],
  };
  const configMode = options.mode;
  if (configMode) {
    const wanted = choices[access]?.find(id => configMode.options.some(o => o.value === id));
    if (wanted && wanted !== configMode.currentValue) await set(configMode.id, wanted);
    return;
  }
  const modes = options.modes?.availableModes;
  const modeId = Array.isArray(modes) && choices[access]?.find(id => modes.some(m => m?.id === id));
  if (options.modes && modeId && modeId !== options.modes.currentModeId) {
    await client.request("session/set_mode", { sessionId, modeId }, 15000);
    options.modes.currentModeId = modeId;
  }
}
