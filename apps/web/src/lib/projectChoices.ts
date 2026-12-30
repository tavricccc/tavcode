import type { Project, Thread } from "@tavcode/shared";

const managedWorktree = /(?:^|[\\/])\.(?:claude|tavcode|codex)[\\/]+worktrees(?:[\\/]|$)/i;

export function collectProjectChoices(projects: Project[], threads: Thread[]) {
  type Location = { environmentId: string; path: string };
  // A folder that is gone from its device fails every time it is chosen, also through old chats.
  const missing = new Set(projects.filter((p) => p.missing).map((p) => JSON.stringify([p.environmentId, p.path])));
  const groups = new Map<string, { key: string; name: string; path: string; locations: Location[] }>();
  const entries = [...projects, ...threads.filter((t) => !t.worktreePath && t.cwd &&
    !projects.some((p) => p.environmentId === t.environmentId && p.path === t.cwd))
    .map((t) => ({ environmentId: t.environmentId, path: t.cwd, name: t.projectName || t.cwd, repoKey: undefined }))];
  for (const p of entries) {
    if (managedWorktree.test(p.path) || missing.has(JSON.stringify([p.environmentId, p.path]))) continue;
    const key = p.repoKey || JSON.stringify([p.environmentId, p.path]);
    const group = groups.get(key) ?? { key, name: p.name, path: p.path, locations: [] as Location[] };
    if (!group.locations.some((l) => l.environmentId === p.environmentId && l.path === p.path))
      group.locations.push(p);
    groups.set(key, group);
  }
  return [...groups.values()];
}

/** The chosen device always wins. Another one is used only when the project is not on it. */
export function locateProject<L extends { environmentId: string }>(
  locations: L[], environmentId: string, isOnline: (id: string) => boolean,
): L | undefined {
  return locations.find((l) => l.environmentId === environmentId)
    ?? locations.find((l) => isOnline(l.environmentId)) ?? locations[0];
}
