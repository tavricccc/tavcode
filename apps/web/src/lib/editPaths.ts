type Payload = Record<string, unknown>;

export function editPaths(p: Payload): string[] {
  const input = p.rawInput as Payload | undefined;
  const paths = new Set<string>();
  function add(value: unknown) {
    if (typeof value === "string" && value.trim()) paths.add(value.trim());
  }
  const content = Array.isArray(p.content) ? p.content : [];
  for (const item of content) if (item?.type === "diff") add(item.path);
  const patch = typeof input === "string" ? input : input?.patch ?? input?.input ?? p.patch;
  if (typeof patch === "string") {
    for (const match of patch.matchAll(/^\*\*\* (?:Update|Add|Delete) File: (.+)$/gm)) add(match[1]);
  }
  if (!paths.size && !/edit|write|patch|create_file|replace|update_file/i.test(
    [p.kind, p.title, p.name, p.toolName].join(" "),
  )) return [];
  if (!paths.size && Array.isArray(p.locations)) for (const loc of p.locations) add(loc?.path);
  if (!paths.size && input?.changes && typeof input.changes === "object") {
    for (const key of Object.keys(input.changes)) add(key);
  }
  if (!paths.size) add(input?.Path ?? input?.path ?? input?.file_path ?? input?.filePath ?? p.path);
  return [...paths];
}
