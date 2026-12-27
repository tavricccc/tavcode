import type {
  ProviderModelInfo,
  ThinkingLevel,
  RuntimeMode,
} from "@tavcode/shared";
import type { AcpClient } from "./client.js";

interface SelectOption {
  id: string;
  category?: string;
  currentValue?: string;
  options?: { value: string; name: string }[];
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
  const config = raw.configOptions ?? [];
  const model = config.find((o) => o.category === "model" || o.id === "model");
  const effort = config.find((o) =>
    /thought_level|thinking|reasoning|effort/.test(o.category + " " + o.id),
  );
  const levels = effort?.options
    ?.map((o) => o.value)
    .filter((v): v is ThinkingLevel =>
      ["low", "medium", "high", "xhigh"].includes(v),
    );
  const models: ProviderModelInfo[] = (
    model?.options
      ?.filter((o) => o.value)
      .map((o) => ({ id: o.value, label: o.name })) ??
    raw.models?.availableModels?.map((o) => ({
      id: o.modelId,
      label: o.name,
    })) ??
    []
  ).map((m) => ({
    ...m,
    thinkingLevels: levels,
    defaultThinkingLevel: levels?.find((v) => v === effort?.currentValue),
  }));
  return {
    models,
    model,
    effort,
    current: model?.currentValue ?? raw.models?.currentModelId,
    modes: raw.modes,
  };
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
    if (response?.configOptions)
      Object.assign(
        options,
        sessionOptions({ ...response, modes: options.modes }),
      );
  };
  if (
    id &&
    id !== options.current &&
    (id !== "default" || options.models.some((m) => m.id === id))
  ) {
    if (options.model) await set(options.model.id, id);
    else await client.sessionSetModel(sessionId, id);
    options.current = id;
  }
  if (
    options.effort &&
    options.effort.currentValue !== level &&
    options.effort.options?.some((o) => o.value === level)
  )
    await set(options.effort.id, level);
  const choices = {
    "approval-required": ["read-only", "default"],
    "auto-accept-edits": ["acceptEdits", "accept-edits", "auto"],
    auto: ["auto", "default"],
    "full-access": ["full-access", "bypassPermissions", "auto"],
  };
  const modeId = choices[access]?.find((id) =>
    options.modes?.availableModes?.some((m) => m.id === id),
  );
  if (options.modes && modeId && modeId !== options.modes.currentModeId) {
    await client.request("session/set_mode", { sessionId, modeId }, 15000);
    options.modes.currentModeId = modeId;
  }
}
