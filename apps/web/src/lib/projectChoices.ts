import type { Project, Thread } from "@tavcode/shared";

const managedWorktree = /(?:^|[\\/])\.(?:claude|tavcode|codex)[\\/]+worktrees(?:[\\/]|$)/i;

export function collectProjectChoices(projects: Project[], threads: Thread[]) {
  type Location = { environmentId: string; path: string };
  const groups = new Map<string, { key: string; name: string; path: string; locations: Location[] }>();
  const entries = [...projects, ...threads.filter((t) => !t.worktreePath && t.cwd &&
    !projects.some((p) => p.environmentId === t.environmentId && p.path === t.cwd))
    .map((t) => ({ environmentId: t.environmentId, path: t.cwd, name: t.projectName || t.cwd, repoKey: undefined }))];
  for (const p of entries) {
    if (managedWorktree.test(p.path)) continue;
    const key = p.repoKey || JSON.stringify([p.environmentId, p.path]);
    const group = groups.get(key) ?? { key, name: p.name, path: p.path, locations: [] as Location[] };
    if (!group.locations.some((l) => l.environmentId === p.environmentId && l.path === p.path))
      group.locations.push(p);
    groups.set(key, group);
  }
  return [...groups.values()];
}
