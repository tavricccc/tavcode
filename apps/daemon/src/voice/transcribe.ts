import type { AppSettings } from "@tavcode/shared";

export type VoiceThinkingLevel = AppSettings["voiceThinkingLevel"];

export function normalizeAudioMimeType(mimeType: string): string {
  const base = (mimeType || "audio/webm").split(";")[0].trim().toLowerCase();
  if (!base || !base.startsWith("audio/")) return "audio/webm";
  return base;
}

export function buildGeminiGenerateContentUrl(baseUrl: string, model: string): string {
  const cleanBase = (baseUrl || "https://generativelanguage.googleapis.com/v1beta").trim().replace(/\/+$/, "");
  if (cleanBase.includes(":generateContent")) return cleanBase;
  const cleanModel = (model || "gemini-2.5-flash").trim().replace(/^models\//, "");
  return `${cleanBase}/models/${encodeURIComponent(cleanModel)}:generateContent`;
}

export function buildGeminiThinkingConfig(
  model: string,
  level: VoiceThinkingLevel,
): Record<string, unknown> | undefined {
  const normalized = (model || "").toLowerCase();
  const isGemini3 = normalized.includes("gemini-3");

  if (isGemini3) {
    switch (level) {
      case "off":
        return { thinkingLevel: "MINIMAL" };
      case "minimal":
        return { thinkingLevel: "MINIMAL" };
      case "low":
        return { thinkingLevel: "LOW" };
      case "medium":
        return { thinkingLevel: "MEDIUM" };
      case "high":
        return { thinkingLevel: "HIGH" };
      default:
        return undefined;
    }
  }

  // Gemini 2.5 and other budget-based thinking models
  switch (level) {
    case "off":
      return { thinkingBudget: 0 };
    case "minimal":
      return { thinkingBudget: 512 };
    case "low":
      return { thinkingBudget: 1024 };
    case "medium":
      return { thinkingBudget: 4096 };
    case "high":
      return { thinkingBudget: 8192 };
    default:
      return undefined;
  }
}

export function extractGeminiTranscriptText(payload: unknown): string {
  const data = payload as {
    candidates?: Array<{
      content?: {
        parts?: Array<{ text?: string; thought?: boolean }>;
      };
    }>;
  };
  const parts = data?.candidates?.[0]?.content?.parts ?? [];
  return parts
    .filter((p) => !p.thought && typeof p.text === "string")
    .map((p) => p.text!)
    .join("")
    .trim();
}

export async function transcribeAudioWithGemini(params: {
  baseUrl: string;
  apiKey: string;
  model: string;
  thinkingLevel: VoiceThinkingLevel;
  prompt: string;
  audioBase64: string;
  mimeType: string;
  allowEmpty?: boolean;
}): Promise<string> {
  const apiKey = params.apiKey.trim();
  const url = buildGeminiGenerateContentUrl(params.baseUrl, params.model);
  if (!apiKey && !/[?&]key=/.test(url)) {
    throw new Error("尚未設定語音輸入 Gemini API Key，請先到「設定 → 語音輸入」設定");
  }

  const thinkingConfig = buildGeminiThinkingConfig(params.model, params.thinkingLevel);
  const body: Record<string, unknown> = {
    contents: [
      {
        role: "user",
        parts: [
          {
            text:
              params.prompt.trim() ||
              "請將這段語音精準轉錄為文字，保留專有名詞與技術術語，直接輸出純文字。",
          },
          {
            inlineData: {
              mimeType: normalizeAudioMimeType(params.mimeType),
              data: params.audioBase64,
            },
          },
        ],
      },
    ],
  };

  if (thinkingConfig) {
    body.generationConfig = { thinkingConfig };
  }

  const headers: Record<string, string> = {
    "Content-Type": "application/json",
  };
  if (apiKey) {
    headers["x-goog-api-key"] = apiKey;
  }

  const res = await fetch(url, {
    method: "POST",
    headers,
    body: JSON.stringify(body),
  });

  const text = await res.text();
  let json: Record<string, unknown> | null = null;
  try {
    json = JSON.parse(text) as Record<string, unknown>;
  } catch {
    // non-json error body
  }

  if (!res.ok) {
    const apiErr = (json?.error as { message?: string } | undefined)?.message;
    throw new Error(apiErr || `Gemini API 錯誤 (${res.status}): ${text.slice(0, 180)}`);
  }

  const transcript = extractGeminiTranscriptText(json);
  if (!transcript && !params.allowEmpty) {
    throw new Error("未辨識到語音內容");
  }
  return transcript;
}
