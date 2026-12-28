import crypto from "node:crypto";
import type { IncomingMessage } from "node:http";
import type { NextFunction, Request, Response } from "express";
import type { DaemonStore } from "../db/store.js";

export const SESSION_COOKIE_NAME = "tavcode_session";

function parseCookies(header: string | undefined): Record<string, string> {
  const out: Record<string, string> = Object.create(null);
  if (!header) return out;
  for (const part of header.split(";")) {
    const idx = part.indexOf("=");
    if (idx <= 0) continue;
    const key = part.slice(0, idx).trim();
    const val = part.slice(idx + 1).trim();
    try { out[key] = decodeURIComponent(val); }
    catch { continue; } // Ignore a malformed cookie without discarding the rest.
  }
  return out;
}

export function isLoopbackRemoteAddress(addr: string | undefined): boolean {
  if (!addr) return false;
  return addr === "127.0.0.1" || addr === "::1" || addr === "::ffff:127.0.0.1";
}

export function isDirectLocalRequest(req: IncomingMessage): boolean {
  // If request arrived through Cloudflare Tunnel or a reverse proxy, treat it as remote even if socket is loopback.
  if (["cf-connecting-ip", "cf-ray", "forwarded", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto"]
    .some(name => req.headers[name] !== undefined)) {
    return false;
  }
  if (req.headers.host && !/^(?:127\.0\.0\.1|localhost|\[::1\])(?::\d+)?$/i.test(req.headers.host)) return false;
  return isLoopbackRemoteAddress(req.socket?.remoteAddress);
}

function timingSafeMatch(a: string, b: string): boolean {
  const ab = Buffer.from(a, "utf8");
  const bb = Buffer.from(b, "utf8");
  if (ab.length !== bb.length) return false;
  return crypto.timingSafeEqual(ab, bb);
}

export function extractAuthToken(req: IncomingMessage): string | null {
  const authHeader = req.headers.authorization;
  if (typeof authHeader === "string" && authHeader.toLowerCase().startsWith("bearer ")) {
    const token = authHeader.slice(7).trim();
    if (token) return token;
  }
  if (req.url) {
    try {
      const parsed = new URL(req.url, "http://127.0.0.1");
      const tokenParam = parsed.searchParams.get("token");
      if (tokenParam) return tokenParam;
    } catch {
      // ignore malformed URL
    }
  }
  // Cross-device requests use explicit credentials. Session cookies belong to
  // the web app served from this same origin.
  const origin = req.headers.origin;
  if (origin && origin !== "http://" + req.headers.host && origin !== "https://" + req.headers.host) return null;
  return parseCookies(req.headers.cookie)[SESSION_COOKIE_NAME] || null;
}

export function clientGrant(token: string, id: string) {
  return crypto.createHmac("sha256", token).update("tavcode-client:" + id).digest("base64url");
}

export function acceptsToken(store: DaemonStore, token: string) {
  if (timingSafeMatch(token, store.getRemoteAuthToken())) return true;
  const id = store.getEnvironmentId();
  return store.listPeers().some((p) => {
    const key = store.getKv("access:" + p.id, "");
    return key && (timingSafeMatch(token, key) || timingSafeMatch(token, clientGrant(key, id)));
  });
}

export function isAuthorizedRequest(req: IncomingMessage, store: DaemonStore): boolean {
  const origin = req.headers.origin;
  const sameOrigin = !origin || origin === "http://" + req.headers.host || origin === "https://" + req.headers.host;
  if (isDirectLocalRequest(req) && (sameOrigin || /^http:\/\/(localhost|127\.0\.0\.1):5173$/.test(origin ?? ""))) return true;
  if (!store.getAppSettings().remoteAuthEnabled) return true;

  const provided = extractAuthToken(req);
  if (!provided) return false;

  return acceptsToken(store, provided);
}

export function createAuthMiddleware(store: DaemonStore) {
  return (req: Request, res: Response, next: NextFunction): void => {
    // Public endpoints required for health probing and pairing handshake
    const p = req.path.toLowerCase();
    if (
      p === "/api/health" ||
      p === "/api/peers/redeem" ||
      p === "/mcp" ||
      !p.startsWith("/api/")
    ) {
      next();
      return;
    }

    if (isAuthorizedRequest(req, store)) {
      next();
      return;
    }

    res.status(401).json({ error: "Unauthorized: valid bearer token or session cookie required for remote access" });
  };
}
