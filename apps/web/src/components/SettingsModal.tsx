import { useSettingsNavigation } from "./useSettingsNavigation";
import { ArrowLeft, Activity, Bot, Mic, Palette, Search, Server, SlidersHorizontal, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { appActions as act, useAppStore } from "../store/useAppStore";
import { EnvironmentsSection } from "./SettingsEnvironments";
import { AppearanceSection, GeneralSection, VoiceSection } from "./SettingsPreferences";
import { ProcessesSection } from "./SettingsProcesses";
import { ProvidersSection } from "./SettingsProviders";
const pages = [
  ["general", "一般", SlidersHorizontal, GeneralSection, "", "通知 機器 編輯器 啟動 系統列 自動恢復 壓縮 清理 空間 資料庫 閒置 自動關閉 記憶體 暫存 代理 worktree"],
  ["appearance", "外觀", Palette, AppearanceSection, "", "主題 深色 淺色 Theme"],
  ["voice", "語音輸入", Mic, VoiceSection, "", "語音 麥克風 Gemini REST Prompt API Key 思考"],
  [
    "providers",
    "服務供應商",
    Bot,
    ProvidersSection,
    "代理程式",
    "帳號 別名 模型 登入 隔離 Claude Codex Antigravity ACP 執行環境 更新",
  ],
  ["environments", "裝置與連線", Server, EnvironmentsSection, "連線", "Cloudflare Tunnel 配對 QR PWA 連結"],
  ["processes", "處理程序", Activity, ProcessesSection, "維護", "背景 孤兒 PID"],
] as const;
export function SettingsModal({ exiting = false }: { exiting?: boolean }) {
  const { settingsSection } = useAppStore();
  const navigation = useSettingsNavigation();
  const close = () => void navigation.leave(act.closeSettings);
  const select = (id: typeof settingsSection) => void navigation.leave(() => act.setSettingsSection(id));
  const [q, set] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.defaultPrevented || e.isComposing) return;
      if (e.key === "Escape") {
        e.preventDefault();
        if (q && document.activeElement === input.current) return set("");
        if (navigation.detail) void navigation.leave();
        else close();
      }
      if (e.key === "/" && !(e.target as HTMLElement).closest("input,textarea")) {
        e.preventDefault();
        input.current?.focus();
      }
    }
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  });
  const [, name, , Page] = pages.find((p) => p[0] === settingsSection)!;
  const items = pages.filter(([id, label, , , , terms]) =>
    (label + terms + id).toLowerCase().includes(q.toLowerCase()),
  );
  const state = exiting ? "exiting" : "open";
  return (
    <div
      className="modal-backdrop veil"
      data-state={state}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div data-slot="dialog-popup" data-state={state} role="dialog" aria-label="設定" className="settings dialog">
        <nav>
          <label>
            <Search />
            <input
              ref={input}
              type="search"
              placeholder="搜尋設定"
              value={q}
              onChange={(e) => set(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.nativeEvent.isComposing && items.length) select(items[0][0]);
              }}
            />
            <kbd>/</kbd>
          </label>
          <div>
            {items.map(([id, label, Icon, , group]) => (
              <div key={id}>
                {group && <small>{group}</small>}
                <button aria-current={id === settingsSection} onClick={() => select(id)}>
                  <Icon />
                  {label}
                </button>
              </div>
            ))}
            {!items.length && <p className="empty">找不到設定</p>}
          </div>
        </nav>
        <div>
          <header>
            {navigation.detail ? (
              <>
                <button className="settings-back" aria-label="返回供應商清單" onClick={() => void navigation.leave()}>
                  <ArrowLeft /> {name}
                </button>
                <span>/</span>
                <strong className="truncate">{navigation.detail.title}</strong>
              </>
            ) : <>設定<span>/</span>{name}</>}
            <button title="關閉設定" onClick={close}>
              <X />
            </button>
          </header>
          <section key={settingsSection}>
            <article>
              <Page navigation={navigation} />
            </article>
          </section>
        </div>
      </div>
    </div>
  );
}
