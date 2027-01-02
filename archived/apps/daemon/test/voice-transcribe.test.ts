import assert from "node:assert/strict";
import test from "node:test";
import {
  buildGeminiGenerateContentUrl,
  buildGeminiThinkingConfig,
  extractGeminiTranscriptText,
  normalizeAudioMimeType,
} from "../src/voice/transcribe.js";

test("buildGeminiGenerateContentUrl supports standard base URLs, proxies, and full endpoints", () => {
  assert.equal(
    buildGeminiGenerateContentUrl("https://generativelanguage.googleapis.com/v1beta", "gemini-2.5-flash"),
    "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent",
  );
  assert.equal(
    buildGeminiGenerateContentUrl("https://proxy.example.com/v1beta/", "models/gemini-3-flash-preview"),
    "https://proxy.example.com/v1beta/models/gemini-3-flash-preview:generateContent",
  );
  assert.equal(
    buildGeminiGenerateContentUrl("https://proxy.example.com/custom:generateContent", "gemini-2.5-pro"),
    "https://proxy.example.com/custom:generateContent",
  );
});

test("buildGeminiThinkingConfig maps Gemini 3 thinkingLevel and Gemini 2.5 thinkingBudget", () => {
  assert.deepEqual(buildGeminiThinkingConfig("gemini-3-flash-preview", "high"), { thinkingLevel: "HIGH" });
  assert.deepEqual(buildGeminiThinkingConfig("gemini-3.1-flash-lite-preview", "low"), { thinkingLevel: "LOW" });
  assert.deepEqual(buildGeminiThinkingConfig("gemini-3-pro", "off"), { thinkingLevel: "MINIMAL" });

  assert.deepEqual(buildGeminiThinkingConfig("gemini-2.5-flash", "off"), { thinkingBudget: 0 });
  assert.deepEqual(buildGeminiThinkingConfig("gemini-2.5-flash", "medium"), { thinkingBudget: 4096 });
  assert.deepEqual(buildGeminiThinkingConfig("gemini-2.5-pro", "high"), { thinkingBudget: 8192 });
});

test("normalizeAudioMimeType strips codec parameters and extractGeminiTranscriptText ignores thought parts", () => {
  assert.equal(normalizeAudioMimeType("audio/webm;codecs=opus"), "audio/webm");
  assert.equal(normalizeAudioMimeType("audio/mp4; codecs=mp4a.40.2"), "audio/mp4");

  const text = extractGeminiTranscriptText({
    candidates: [
      {
        content: {
          parts: [
            { text: "internal reasoning...", thought: true },
            { text: "幫我檢查一下 " },
            { text: "Composer.tsx" },
          ],
        },
      },
    ],
  });
  assert.equal(text, "幫我檢查一下 Composer.tsx");
});
