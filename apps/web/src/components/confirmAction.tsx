import { createRoot } from "react-dom/client";

export function confirmAction(message: string, action: string): Promise<boolean> {
  const previous = document.activeElement;
  const host = document.createElement("div");
  const siblings = Array.from(document.body.children).filter(
    (el): el is HTMLElement => el instanceof HTMLElement && !el.inert,
  );
  for (const el of siblings) el.inert = true;
  document.body.append(host);
  const root = createRoot(host);
  return new Promise((resolve) => {
    function finish(accepted: boolean) {
      window.removeEventListener("keydown", handleKey, true);
      root.unmount();
      host.remove();
      for (const el of siblings) el.inert = false;
      if (previous instanceof HTMLElement) previous.focus({ preventScroll: true });
      resolve(accepted);
    }
    function handleKey(event: KeyboardEvent) {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        finish(false);
      } else if (event.key === "Tab") {
        event.preventDefault();
        const [cancel, accept] = host.querySelectorAll("button");
        (document.activeElement === cancel ? accept : cancel)?.focus();
      }
    }
    window.addEventListener("keydown", handleKey, true);
    root.render(
      <div className="confirm-overlay" onClick={(e) => {
        if (e.target === e.currentTarget) finish(false);
      }}>
        <section role="alertdialog" aria-modal="true" aria-labelledby="confirm-message">
          <h2 id="confirm-message">{message}</h2>
          <div>
            <button autoFocus onClick={() => finish(false)}>取消</button>
            <button onClick={() => finish(true)}>{action}</button>
          </div>
        </section>
      </div>,
    );
  });
}
