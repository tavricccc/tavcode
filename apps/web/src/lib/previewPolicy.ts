export interface PreviewCapabilitiesInput {
  threadEnvId?: string | null;
  localEnvId?: string | null;
  hasDesktopBridge: boolean;
  isFolder: boolean;
  hasLocalDiskPath: boolean;
  isOffline: boolean;
}

export interface PreviewCapabilities {
  isLocalDevice: boolean;
  isDesktopApp: boolean;
  isOffline: boolean;
  canOpenInOs: boolean;
  canRevealInExplorer: boolean;
  canOpenFolderInExplorer: boolean;
  canDownload: boolean;
}

/**
 * Determines allowed Quick Look / preview actions by comparing the conversation's
 * owning device (`threadEnvId`) against the local daemon (`localEnvId`) and the
 * presence of the native desktop bridge — never by URL string heuristics alone.
 *
 * Rules:
 * - Local desktop app viewing a local-device file/folder: NEVER shows Download.
 *   Real local files show Open (system default) + Reveal in Explorer;
 *   real local folders show Open in Explorer.
 * - Remote device (whether in desktop app or browser): NEVER invokes local OS open/reveal;
 *   files can be downloaded when the remote device is online.
 * - Browser without desktop bridge: shows only capabilities supported by the browser
 *   (in-place preview + download for files when online).
 */
export function getPreviewCapabilities(input: PreviewCapabilitiesInput): PreviewCapabilities {
  const isLocalDevice = Boolean(
    input.localEnvId && input.threadEnvId && input.threadEnvId === input.localEnvId,
  );
  const isDesktopApp = Boolean(input.hasDesktopBridge);
  const isLocalDesktop = isDesktopApp && isLocalDevice;

  if (isLocalDesktop) {
    return {
      isLocalDevice: true,
      isDesktopApp: true,
      isOffline: input.isOffline,
      canOpenInOs: !input.isFolder && input.hasLocalDiskPath,
      canRevealInExplorer: !input.isFolder && input.hasLocalDiskPath,
      canOpenFolderInExplorer: input.isFolder && input.hasLocalDiskPath,
      // Local desktop preview NEVER shows Download.
      canDownload: false,
    };
  }

  return {
    isLocalDevice,
    isDesktopApp,
    isOffline: input.isOffline,
    canOpenInOs: false,
    canRevealInExplorer: false,
    canOpenFolderInExplorer: false,
    canDownload: !input.isFolder && !input.isOffline,
  };
}

export function unsupportedPreviewHint(caps: PreviewCapabilities): string {
  if (caps.canOpenInOs || caps.canRevealInExplorer) {
    return "請改用上方「開啟」或「在檔案總管中顯示」";
  }
  if (caps.canDownload) {
    return "請下載原檔";
  }
  if (caps.isOffline) {
    return "裝置離線，無法讀取此檔案";
  }
  return "目前環境不支援直接預覽此格式";
}
