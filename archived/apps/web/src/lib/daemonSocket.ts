import type { WsClientMessage, WsServerMessage } from "@tavcode/shared";

export type WsConnectionState = "connecting" | "connected" | "disconnected";

interface SocketOptions {
  url: () => string;
  onState?: (state: WsConnectionState) => void;
  onMessage: (msg: WsServerMessage) => void;
}

/** The daemon hello authenticates the socket. A TCP open alone is insufficient. */
export class DaemonSocket {
  private ws: WebSocket | null = null;
  private timer?: number;
  private attempts = 0;
  private disposed = false;
  private readonly cursors = new Map<string, number>();
  connected = false;
  reconnected = false;

  private readonly options: SocketOptions;

  constructor(options: SocketOptions) {
    this.options = options;
    window.addEventListener("online", this.wake);
    document.addEventListener("visibilitychange", this.wake);
  }

  private wake = () => {
    if (document.hidden || this.disposed) return;
    if (this.connected) this.ping();
    else if (!this.ws) this.connect();
  };

  connect() {
    if (this.disposed) return;
    this.cleanup();
    this.options.onState?.("connecting");
    let ws: WebSocket;
    try {
      ws = new WebSocket(this.options.url());
    } catch {
      this.disconnect();
      return;
    }
    this.ws = ws;
    this.timer = window.setTimeout(this.disconnect, 12_000);
    ws.onclose = ws.onerror = this.disconnect;
    ws.onmessage = ev => {
      let msg: WsServerMessage;
      try {
        msg = JSON.parse(String(ev.data));
      } catch {
        return;
      }
      if (!msg || typeof msg !== "object") return;
      if (msg.type === "hello") {
        this.connected = true;
        this.reconnected = this.attempts > 0;
        this.attempts = 0;
        this.schedulePing();
        for (const [threadId, afterSeq] of this.cursors) {
          if (this.reconnected && !msg.supportsThreadResync) {
            // Legacy daemons silently stop replay at 1,000 events.
            this.cursors.delete(threadId);
            this.options.onMessage({ type: "thread_resync", threadId });
          } else {
            this.send({ type: "subscribe_thread", threadId, afterSeq });
          }
        }
        this.options.onState?.("connected");
      } else if (msg.type === "pong") {
        this.schedulePing();
      } else if (msg.type === "thread_event") {
        const { threadId, seq } = msg.event;
        const cursor = this.cursors.get(threadId);
        if (cursor === undefined) return;
        // Ephemeral live streaming events carry seq === 0 and must pass through without rewinding the persisted cursor.
        if (seq > 0) {
          if (seq <= cursor) return;
          this.cursors.set(threadId, seq);
        }
      } else if (msg.type === "thread_resync") {
        if (!this.cursors.delete(msg.threadId)) return;
      }
      this.options.onMessage(msg);
    };
  }

  private schedulePing() {
    window.clearTimeout(this.timer);
    this.timer = window.setTimeout(this.ping, 25_000);
  }

  private ping = () => {
    window.clearTimeout(this.timer);
    this.timer = window.setTimeout(this.disconnect, 10_000);
    this.send({ type: "ping" });
  };

  private disconnect = () => {
    this.cleanup();
    if (this.disposed) return;
    const delay = Math.min(15_000, 800 * Math.pow(1.6, this.attempts++));
    this.timer = window.setTimeout(() => this.connect(), delay);
    this.options.onState?.("disconnected");
  };

  private send(msg: WsClientMessage) {
    if (this.connected && this.ws?.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify(msg));
  }

  hasThread(threadId: string) {
    return this.cursors.has(threadId);
  }

  subscribeThread(threadId: string, afterSeq: number) {
    this.cursors.set(threadId, afterSeq);
    this.send({ type: "subscribe_thread", threadId, afterSeq });
  }

  unsubscribeThread(threadId: string) {
    if (this.cursors.delete(threadId)) this.send({ type: "unsubscribe_thread", threadId });
  }

  private cleanup() {
    window.clearTimeout(this.timer);
    this.connected = false;
    const ws = this.ws;
    this.ws = null;
    if (!ws) return;
    ws.onmessage = ws.onclose = ws.onerror = null;
    ws.close();
  }

  dispose() {
    this.disposed = true;
    window.removeEventListener("online", this.wake);
    document.removeEventListener("visibilitychange", this.wake);
    this.cleanup();
    this.cursors.clear();
  }
}
