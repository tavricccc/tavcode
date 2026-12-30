import type { ProviderInstance } from "@tavcode/shared";

type Selection = { providerInstanceId: string; model: string; thinkingLevel: string };

/**
 * Account ids such as `inst_claude_shared` are the same on every device, so an id
 * match alone does not mean the model exists there too. Returns the selection
 * unchanged when it works on these accounts, or the closest one that does.
 */
export function fitSelection<T extends Selection>(instances: ProviderInstance[], current: T): T {
  const enabled = instances.filter((i) => i.enabled);
  const account = enabled.find((i) => i.id === current.providerInstanceId);
  const models = account?.models ?? [];
  // An account whose models have not been read yet cannot contradict the choice.
  if (account && (!models.length || models.some((m) => m.id === current.model))) return current;
  const target = account ?? enabled[0];
  if (!target) return current.providerInstanceId ? { ...current, providerInstanceId: "", model: "" } : current;
  const model = target.models?.find((m) => m.id === target.defaultModel) ?? target.models?.[0];
  const levels = model?.thinkingLevels;
  return {
    ...current,
    providerInstanceId: target.id,
    model: model?.id ?? target.defaultModel ?? "",
    thinkingLevel: levels?.length && !levels.some((l) => l === current.thinkingLevel)
      ? model?.defaultThinkingLevel ?? levels[0]
      : current.thinkingLevel,
  };
}
