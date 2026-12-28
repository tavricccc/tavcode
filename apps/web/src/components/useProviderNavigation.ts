import type { DriverKind } from "@tavcode/shared";
import { useRef, useState } from "react";
import { confirmAction } from "./confirmAction";

type ProviderDetail =
  | { kind: "account"; title: string; id: string }
  | { kind: "runtime"; title: string; driver: DriverKind };

export function useProviderNavigation() {
  const [detail, setDetail] = useState<ProviderDetail | null>(null);
  const editing = useRef({ dirty: false, busy: false });

  async function leave(next?: () => void) {
    if (editing.current.busy) return;
    if (editing.current.dirty && !(await confirmAction("要放棄尚未儲存的變更嗎？", "放棄變更"))) return;
    setDetail(null);
    next?.();
  }

  return { detail, setDetail, editing, leave };
}

export type ProviderNavigation = ReturnType<typeof useProviderNavigation>;
