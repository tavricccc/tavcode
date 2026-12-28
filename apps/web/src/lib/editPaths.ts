type Payload = Record<string, unknown>;

const MUTATING_KINDS = new Set(["edit", "delete", "move"]);

export function editPaths(p: Payload): string[] {
  const input = p.rawInput as Payload | undefined;
  const paths = new Set<string>();
  function add(value: unknown) {
    if (typeof value === "string" && value.trim()) paths.add(value.trim());
  }
  // 1. Standard ACP ToolCallContent::Diff
  const content = Array.isArray(p.content) ? p.content : [];
  for (const item of content) if (item?.type === "diff") add(item.path);

  // 2. Standard ACP ToolCallLocation[] for mutating ToolCallKind
  const kind = typeof p.kind === "string" ? p.kind.toLowerCase() : "";
  if (!paths.size && MUTATING_KINDS.has(kind) && Array.isArray(p.locations)) {
    for (const loc of p.locations) add(loc?.path);
  }

  // 3. Fallback for adapters that omit ACP diff/locations or leave kind unspecified
  if (!paths.size && (!kind || kind === "other" || MUTATING_KINDS.has(kind))) {
    const patch = typeof input === "string" ? input : input?.patch ?? input?.input ?? p.patch;
    if (typeof patch === "string") {
      for (const match of patch.matchAll(/^\*\*\* (?:Update|Add|Delete) File: (.+)$/gm)) add(match[1]);
    }
    const isMutating =
      MUTATING_KINDS.has(kind) ||
      /edit|write|patch|create_file|replace|update_file/i.test([p.title, p.name, p.toolName].join(" "));
    if (!paths.size && isMutating) {
      if (Array.isArray(p.locations)) for (const loc of p.locations) add(loc?.path);
      if (!paths.size && input?.changes && typeof input.changes === "object") {
        for (const key of Object.keys(input.changes)) add(key);
      }
      if (!paths.size) add(input?.Path ?? input?.path ?? input?.file_path ?? input?.filePath ?? p.path);
    }
  }
  return [...paths];
}
