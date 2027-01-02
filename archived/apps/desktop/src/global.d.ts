import type { TavcodeDesktopApi } from "./preload";

declare global {
  interface Window {
    tavcodeDesktop: TavcodeDesktopApi;
  }
}

export {};
