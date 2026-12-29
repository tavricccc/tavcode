/** Each main conversation keeps its own side panel; switching never carries one over. */
interface Tab { id: string; kind: string }

export interface SurfaceView<T extends Tab> {
  surfaceOpen: boolean;
  surfaceTabs: T[];
  activeSurfaceTabId: string | null;
}

export class ThreadSurfaces<T extends Tab> {
  private saved = new Map<string | null, SurfaceView<T>>();

  save(id: string | null, { surfaceOpen, surfaceTabs, activeSurfaceTabId }: SurfaceView<T>) {
    if (surfaceTabs.length) this.saved.set(id, { surfaceOpen, surfaceTabs, activeSurfaceTabId });
    else this.saved.delete(id);
  }

  /** Tabs that `keep` rejects (for example a deleted subagent) are dropped. */
  restore(id: string | null, keep: (tab: T) => boolean): SurfaceView<T> {
    const view = this.saved.get(id);
    const surfaceTabs = view?.surfaceTabs.filter(keep) ?? [];
    const active = view?.activeSurfaceTabId ?? null;
    return {
      surfaceTabs,
      surfaceOpen: Boolean(view?.surfaceOpen && surfaceTabs.length),
      // "" is the panel chooser, which has no tab of its own.
      activeSurfaceTabId: active === "" || surfaceTabs.some(tab => tab.id === active)
        ? active : surfaceTabs.at(-1)?.id ?? null,
    };
  }

  forget(id: string) {
    this.saved.delete(id);
  }
}
