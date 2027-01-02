import test from "node:test";
import assert from "node:assert/strict";
import { fileName, turnImages } from "./src/lib/conversationFiles.ts";
import { mergeEvent } from "./src/lib/mergeEvent.ts";
import { delimited, archivePreview } from "./src/lib/documentPreview.ts";
import { zipSync } from "fflate";
import { messageFiles, parseCodespanFileRef, parseFileRef } from "@tavcode/shared";
import { formatInlineFileToken } from "./src/lib/composerDom.ts";
import { responseBlob } from "./src/lib/responseBlob.ts";
import { createStreamParser, renderMarkdown, renderTextWithThreadRefs } from "./src/lib/markdown.ts";
import { stabilizeMarkdown } from "./src/lib/streamMarkdown.ts";
import { getPreviewCapabilities, isUnpreviewableName, unsupportedPreviewHint } from "./src/lib/previewPolicy.ts";

test("preview limits apply to actual bytes even without a reliable length header", async () => {
  for (const headers of [{}, {"Content-Length":"1"}, {"Content-Length":"100"}]) {
    await assert.rejects(responseBlob(new Response("abcd",{headers}),3), /超過預覽上限/);
  }
  const blob = await responseBlob(new Response("abcd",{headers:{"Content-Type":"image/png"}}),4);
  assert.equal(blob.type,"image/png");
  assert.equal(await blob.text(),"abcd");
  assert.equal((await responseBlob(new Response("abcd"),Infinity)).size,4);
  const told = [];
  const parts = new ReadableStream({ start(c) { for (const n of [1, 1, 2]) c.enqueue(new Uint8Array(n)); c.close(); } });
  await responseBlob(new Response(parts, { headers: { "Content-Length": "4" } }), Infinity, p => told.push(p));
  assert.deepEqual(told, [25, 50, 100]);
});

test("composer file references round-trip punctuation and preserve source locations", () => {
  for (const file of ["C:/報告(新版).png", "C:/docs/a&b.png", "C:/完成 100%.txt", "/tmp/無副檔名"]) {
    assert.deepEqual([...messageFiles(formatInlineFileToken(file))], [file]);
  }
  const ref = parseFileRef("file:///C:/a%20b.ts#L30-L33");
  assert.deepEqual([ref.path,ref.line,ref.endLine], ["C:/a b.ts",30,33]);
  assert.equal(parseFileRef("code.ts","名稱:87").line, 87);
  assert.deepEqual([...messageFiles("C:/test.ts:12:4")], ["C:/test.ts"]);
});

test("tool snapshots win over paths in the same turn, including merged tool results", () => {
  const events = [];
  const add = (id,kind,payload) => mergeEvent(events, {id,kind,payload,threadId:"t"});
  add("a","user_message",{});
  add("b","tool_call",{toolCallId:"x",rawInput:{path:"photo.png"}});
  add("c","tool_update",{toolCallId:"x",content:[{type:"content",content:{type:"image",mimeType:"image/png",data:"YWJj"}}]});
  add("d","assistant_message",{content:"![photo](photo.png) [another](other.webp)"});
  add("e","user_message",{});
  add("f","assistant_message",{content:"![photo](photo.png)"});
  const groups = turnImages(events);
  assert.deepEqual(groups.get("e").map(f=>f.path), ["photo.png","other.webp"]);
  assert.equal(groups.get("e")[0].src,"data:image/png;base64,YWJj");
  assert.equal(groups.get("")[0].eventId,"f");
});

test("quoted tables and ZIP previews", () => {
  assert.deepEqual(delimited('a,"b,c"\r\n"d""e",f',","), [["a","b,c"],['d"e',"f"]]);
  assert.equal(archivePreview(zipSync({"hello.txt":new Uint8Array()}),"zip")[0].text,"hello.txt");
});

test("successive tool snapshots survive content replacement and mirrored raw output", () => {
  const events = [];
  const add = (id, payload) => mergeEvent(events, {id, threadId:"t",
    kind:id === "a" ? "tool_call" : "tool_update", payload:{toolCallId:"read", ...payload}});
  const photo = data => ({type:"image", mimeType:"image/png", data});
  add("a", {rawInput:{path:"chart.png"}});
  add("b", {content:[photo("YQ==")], rawOutput:[photo("YQ==")]});
  add("c", {content:[photo("Yg==")], rawOutput:[photo("Yg==")]});
  add("d", {content:[], rawOutput:{status:"complete"}});
  assert.deepEqual(turnImages(events).get("").map(f => [f.path, f.src]), [
    ["chart.png", "data:image/png;base64,YQ=="],
    ["chart.png", "data:image/png;base64,Yg=="],
  ]);
});

test("folders, extensionless files, Win/POSIX/relative/file URI, and CJK spaces parse cleanly without blank links", () => {
  // Folders (with and without trailing slash)
  const winFolder = parseFileRef("C:\\Users\\tav\\專案 資料夾\\");
  assert.equal(winFolder?.path, "C:/Users/tav/專案 資料夾");
  assert.equal(winFolder?.kind, "folder");

  const uriFolder = parseFileRef("file:///C:/Users/tav/%E5%B0%88%E6%A1%88%20%E8%B3%87%E6%96%99%E5%A4%BE/");
  assert.equal(uriFolder?.path, "C:/Users/tav/專案 資料夾");
  assert.equal(uriFolder?.kind, "folder");

  const posixFolder = parseFileRef("/Users/tav/projects/tavcode");
  assert.equal(posixFolder?.path, "/Users/tav/projects/tavcode");
  assert.equal(posixFolder?.kind, "folder");

  const relFolder = parseFileRef("apps/web/src/");
  assert.equal(relFolder?.path, "apps/web/src");
  assert.equal(relFolder?.kind, "folder");

  const singleRelFolder = parseFileRef("sub%20dir/");
  assert.equal(singleRelFolder?.path, "sub dir");
  assert.equal(singleRelFolder?.kind, "folder");

  // Extensionless files
  for (const name of ["Makefile", "Dockerfile", "LICENSE", "apps/daemon/Dockerfile"]) {
    const ref = parseFileRef(name);
    assert.ok(ref, `expected ${name} to parse`);
    assert.equal(ref.kind, "file");
  }

  // Rejects UNC, javascript:, and normal web URLs as file refs
  assert.equal(parseFileRef("\\\\server\\share\\file.txt"), undefined);
  assert.equal(parseFileRef("file://evil/share/file.txt"), undefined);
  assert.equal(parseFileRef("https://example.com/docs"), undefined);
  assert.equal(parseFileRef("mailto:test@example.com"), undefined);
  assert.equal(parseFileRef("javascript:alert(1)"), undefined);

  // Codespan avoids slash commands and JS property accesses while accepting paths & extensionless files
  assert.equal(parseCodespanFileRef("/plan"), undefined);
  assert.equal(parseCodespanFileRef("res.json"), undefined);
  assert.equal(parseCodespanFileRef("foo.bar()"), undefined);
  assert.equal(parseCodespanFileRef("apps/web/src")?.kind, "folder");
  for (const name of ["deepseek/deepseek-v4-pro", "deepseek/deepseek-v3.2"]) assert.equal(parseCodespanFileRef(name), undefined);
  for (const path of ["src/main.rs", "docker/Dockerfile", "./x", "apps/web/"]) assert.ok(parseCodespanFileRef(path), path);
  assert.equal(parseCodespanFileRef("docs/")?.kind, "folder");
  assert.equal(parseCodespanFileRef("docs/")?.path, "docs");
  assert.equal(parseCodespanFileRef("apps\\")?.kind, "folder");
  assert.equal(parseCodespanFileRef("Makefile")?.kind, "file");
  assert.equal(parseCodespanFileRef("/tmp/無副檔名")?.path, "/tmp/無副檔名");
  assert.equal(parseCodespanFileRef("C:\\My Docs\\報告.pdf")?.path, "C:/My Docs/報告.pdf");

  // Rendered Markdown: folders become message-file buttons (never href="#" target="_blank"),
  // normal web links stay normal, unsafe schemes become inert spans.
  const md = [
    "請看 [專案資料夾](C:/projects/tavcode/) 與 `apps/web/src` 與 `Makefile`。",
    "行號 [fileRef.ts:12-20](packages/shared/src/fileRef.ts#L12-L20) 與圖片 ![圖](photo.png)。",
    "一般連結 [文件](https://example.com/guide) 與 [信箱](mailto:hi@example.com) 與 [危險](javascript:alert(1))。",
    "裸路徑 C:\\Users\\tav\\docs 和 ./apps/web/src。",
  ].join("\n\n");
  const html = renderMarkdown(md, true);
  assert.match(html, /data-file="C:\/projects\/tavcode"[^>]*data-ref-kind="folder"/);
  assert.match(html, /data-file="apps\/web\/src"[^>]*data-ref-kind="folder"/);
  assert.match(html, /data-file="Makefile"[^>]*data-ref-kind="file"/);
  assert.match(html, /data-file="packages\/shared\/src\/fileRef\.ts"[^>]*data-line="12" data-end-line="20"/);
  assert.match(html, /data-file="photo\.png"[^>]*data-ref-kind="image"/);
  assert.match(html, /data-file="C:\/Users\/tav\/docs"/);
  assert.match(html, /data-file="\.\/apps\/web\/src"/);
  assert.match(html, /<a href="https:\/\/example\.com\/guide" target="_blank" rel="noopener noreferrer">文件<\/a>/);
  assert.match(html, /<a href="mailto:hi@example\.com" target="_blank" rel="noopener noreferrer">信箱<\/a>/);
  assert.match(html, /<span class="unsafe-link">危險<\/span>/);
  assert.doesNotMatch(html, /href="#"[^>]*target="_blank"/);
  assert.doesNotMatch(html, /javascript:/i);

  // User bubble text preserves folder links and bare paths without swallowing trailing punctuation
  const userHtml = renderTextWithThreadRefs("幫我看 C:/projects/tavcode，謝謝");
  assert.match(userHtml, /data-file="C:\/projects\/tavcode"/);
  assert.match(userHtml, /<\/button>，謝謝/);

  // Streaming parser produces identical folder/file buttons with no broken # target=_blank links
  const parser = createStreamParser(true);
  for (let i = 1; i <= md.length; i += 7) {
    const partial = parser(stabilizeMarkdown(md.slice(0, i)));
    assert.doesNotMatch(partial.head + partial.tail, /href="#"[^>]*target="_blank"/);
  }
  const finalStream = parser(md);
  assert.match(finalStream.head + finalStream.tail, /data-file="C:\/projects\/tavcode"[^>]*data-ref-kind="folder"/);
});

test("preview capability policy enforces local desktop, remote device, and web browser rules", () => {
  // 1. Local desktop + truly local file: Open + Reveal, NEVER Download
  const localDesktopFile = getPreviewCapabilities({
    threadEnvId: "env_local",
    localEnvId: "env_local",
    hasDesktopBridge: true,
    isFolder: false,
    hasLocalDiskPath: true,
    isOffline: false,
  });
  assert.deepEqual(localDesktopFile, {
    isLocalDevice: true,
    isDesktopApp: true,
    isOffline: false,
    canOpenInOs: true,
    canRevealInExplorer: true,
    canOpenFolderInExplorer: false,
    canDownload: false,
  });
  assert.match(unsupportedPreviewHint(localDesktopFile), /開啟/);
  assert.doesNotMatch(unsupportedPreviewHint(localDesktopFile), /下載/);

  // 2. Local desktop + truly local folder: Open folder in Explorer, NEVER Download
  const localDesktopFolder = getPreviewCapabilities({
    threadEnvId: "env_local",
    localEnvId: "env_local",
    hasDesktopBridge: true,
    isFolder: true,
    hasLocalDiskPath: true,
    isOffline: false,
  });
  assert.equal(localDesktopFolder.canOpenFolderInExplorer, true);
  assert.equal(localDesktopFolder.canOpenInOs, false);
  assert.equal(localDesktopFolder.canRevealInExplorer, false);
  assert.equal(localDesktopFolder.canDownload, false);

  // 3. Desktop app viewing REMOTE thread: Download allowed for files, NEVER local OS open/reveal
  const remoteOnDesktopFile = getPreviewCapabilities({
    threadEnvId: "env_remote_mac",
    localEnvId: "env_local",
    hasDesktopBridge: true,
    isFolder: false,
    hasLocalDiskPath: true,
    isOffline: false,
  });
  assert.equal(remoteOnDesktopFile.isLocalDevice, false);
  assert.equal(remoteOnDesktopFile.canOpenInOs, false);
  assert.equal(remoteOnDesktopFile.canRevealInExplorer, false);
  assert.equal(remoteOnDesktopFile.canOpenFolderInExplorer, false);
  assert.equal(remoteOnDesktopFile.canDownload, true);

  // 4. Desktop app viewing REMOTE folder: neither OS open nor download
  const remoteOnDesktopFolder = getPreviewCapabilities({
    threadEnvId: "env_remote_mac",
    localEnvId: "env_local",
    hasDesktopBridge: true,
    isFolder: true,
    hasLocalDiskPath: true,
    isOffline: false,
  });
  assert.equal(remoteOnDesktopFolder.canOpenFolderInExplorer, false);
  assert.equal(remoteOnDesktopFolder.canDownload, false);

  // 5. Web browser (no native bridge) viewing local or remote online file: download only
  const webFile = getPreviewCapabilities({
    threadEnvId: "env_local",
    localEnvId: "env_local",
    hasDesktopBridge: false,
    isFolder: false,
    hasLocalDiskPath: true,
    isOffline: false,
  });
  assert.equal(webFile.canOpenInOs, false);
  assert.equal(webFile.canRevealInExplorer, false);
  assert.equal(webFile.canDownload, true);

  // 6. Offline device: download disabled and clear offline hint
  const offlineFile = getPreviewCapabilities({
    threadEnvId: "env_remote_mac",
    localEnvId: "env_local",
    hasDesktopBridge: false,
    isFolder: false,
    hasLocalDiskPath: true,
    isOffline: true,
  });
  assert.equal(offlineFile.canDownload, false);
  assert.match(unsupportedPreviewHint(offlineFile), /離線/);

  // 7. Drilled-down child file uses child basename rather than parent folder name
  assert.equal(
    fileName({ threadId: "t", path: "C:/projects/tavcode", subpath: "nested/sub/report.txt", kind: "folder" }),
    "report.txt",
  );
});

test("file links carry the Lucide icon of their type", () => {
  const html = renderMarkdown("[a](C:/x/a.PNG) [b](C:/x/main.rs) [c](C:/x/dir/) [d](C:/x/Makefile)", true);
  const icons = [...html.matchAll(/class="file-icon" data-icon="([^"]+)"/g)].map(match => match[1]);
  assert.deepEqual(icons, ["file-image", "file-code-2", "folder", "file"]);
});

test("programs and archives are never previewed", () => {
  for (const name of ["Setup.EXE", "backup.7z", "old.doc"]) assert.equal(isUnpreviewableName(name), true);
  for (const name of ["report.pdf", "exe", "Makefile", "run.ps1", "files.zip"]) assert.equal(isUnpreviewableName(name), false);
});
