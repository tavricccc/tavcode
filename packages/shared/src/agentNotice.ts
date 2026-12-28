/** Startup banner the Claude ACP adapter injects as if it were assistant output. */
const remoteControlNotice =
  /\s*> \*\*Remote Control connected:\*\*[^\n]*(?:\n>[^\n]*)*\s*/g;

/** Removes adapter banners; returns "" when nothing else was said. */
export function stripAgentNotices(text: string): string {
  if (!text.includes("**Remote Control connected:**")) return text;
  return text.replace(remoteControlNotice, "\n\n").trim();
}
