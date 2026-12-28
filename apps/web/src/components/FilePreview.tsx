import React, { useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, Download } from "lucide-react";
import type { PDFDocumentProxy } from "pdfjs-dist";
import { fileName, type ConversationFile } from "../lib/conversationFiles";
import { renderMarkdown } from "../lib/markdown";
import { isMarkdownPath } from "../lib/format";
import { download, useFileBlob } from "./ConversationFiles";
import { useImagePreview } from "./useImagePreview";

function Pdf({ blob }: { blob: Blob }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [doc, setDoc] = useState<PDFDocumentProxy>();
  const [page, setPage] = useState(1);
  const [error, setError] = useState("");
  useEffect(() => {
    let disposed = false;
    let destroy: (() => void) | undefined;
    void (async () => {
      const pdf = await import("pdfjs-dist/legacy/build/pdf.mjs");
      pdf.GlobalWorkerOptions.workerSrc = (await import("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url")).default;
      const data = await blob.arrayBuffer();
      if (disposed) return;
      const task = pdf.getDocument({ data, maxImageSize: 24000000 });
      destroy = () => void task.destroy();
      task.onPassword = () => setError("加密 PDF 請下載後開啟");
      const result = await task.promise;
      if (!disposed) setDoc(result);
    })().catch(err => { if (!disposed) setError(String(err)); });
    return () => { disposed = true; destroy?.(); };
  }, [blob]);
  useEffect(() => {
    if (!doc) return;
    let disposed = false;
    let cancel: (() => void) | undefined;
    void doc.getPage(page).then(p => {
      const target = canvas.current;
      if (!target || disposed) return;
      const { width, height } = p.getViewport({scale:1});
      const viewport = p.getViewport({scale: Math.min(1600 / width, 3200 / height)});
      target.width = viewport.width;
      target.height = viewport.height;
      const task = p.render({ canvas: target, viewport });
      cancel = () => task.cancel();
      return task.promise;
    }).catch(err => { if (!disposed) setError(String(err)); });
    return () => { disposed = true; cancel?.(); };
  }, [doc, page]);
  if (error) return <p>{error}</p>;
  if (!doc) return <p>載入 PDF…</p>;
  return <><nav>
    <button title="上一頁" disabled={page <= 1} onClick={() => setPage(page-1)}><ChevronLeft/></button>
    {page} / {doc.numPages}
    <button title="下一頁" disabled={page >= doc.numPages} onClick={() => setPage(page+1)}><ChevronRight/></button>
  </nav><canvas ref={canvas}/></>;
}

function Source({ text, file }: { text: string; file: ConversationFile }) {
  const focus = useRef<HTMLElement>(null);
  const { line, endLine } = file;
  useEffect(() => {
    const target = focus.current;
    const panel = target?.closest("article");
    if (target && panel) panel.scrollTop += target.getBoundingClientRect().top -
      panel.getBoundingClientRect().top - panel.clientHeight / 3;
  }, [line, endLine, text]);
  if (!line) return <pre>{text}</pre>;
  const lines = text.split(/\r?\n/);
  if (line > lines.length) return <><p>預覽範圍內沒有第 {line} 行</p><pre>{text}</pre></>;
  const last = Math.max(line, endLine || line);
  return <pre>{line > 1 && lines.slice(0, line-1).join("\n") + "\n"}
    <mark ref={focus}>{lines.slice(line-1, last).join("\n") || " "}</mark>
    {last < lines.length && "\n" + lines.slice(last).join("\n")}</pre>;
}

function staticHtml(text: string) {
  const template = document.createElement("template");
  template.innerHTML = text;
  template.content.querySelectorAll("script, iframe, object, embed, meta, base, link").forEach(node => node.remove());
  template.content.querySelectorAll("a,area").forEach(node => {
    node.removeAttribute("href");
    node.removeAttribute("xlink:href");
  });
  const policy = "default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";
  return `<!doctype html><meta http-equiv="Content-Security-Policy" content="${policy}">${template.innerHTML}`;
}

async function documentContent(blob: Blob, file: ConversationFile, ext: string, source: boolean) {
  const { archivePreview, delimited } = await import("../lib/documentPreview");
  if (/^(docx|xlsx|pptx|odt|ods|odp|zip|docm|xlsm|pptm)$/.test(ext)) {
    const bytes = new Uint8Array(await blob.arrayBuffer());
    return archivePreview(bytes, ext).map((part,i) => <section key={i}><h4>{part.title}</h4>
      {part.rows ? table(part.rows) : <pre>{part.text}</pre>}</section>);
  }
  const bytes = new Uint8Array(await blob.slice(0, 1024 * 1024).arrayBuffer());
  const utf16 = bytes[0] === 255 && bytes[1] === 254 ? "utf-16le" : bytes[0] === 254 && bytes[1] === 255 ? "utf-16be" : "";
  if (!utf16 && bytes.subarray(0,8192).includes(0)) throw Error("無法預覽此二進位格式，請下載原檔");
  const text = new TextDecoder(utf16 || "utf-8").decode(bytes);
  const raw = <Source text={text} file={file}/>;
  return <>{blob.size > bytes.length && <p>只顯示前 1 MB</p>}
    {source ? raw : ext === "csv" || ext === "tsv" ? <><p>最多 500 列、100 欄</p>{table(delimited(text, ext === "csv" ? "," : "\t"))}</> :
      isMarkdownPath(file.path) ? <div className="chat-markdown" dangerouslySetInnerHTML={{ __html: renderMarkdown(text) }}/> :
      /^(html?|xhtml)$/.test(ext) ? <iframe title="靜態 HTML 預覽" sandbox="" referrerPolicy="no-referrer" srcDoc={staticHtml(text)}/> : raw}</>;
}

function table(rows: string[][]) {
  return <table><tbody>{rows.map((row,i) => <tr key={i}>{row.map((cell,j) => <td key={j}>{cell}</td>)}</tr>)}</tbody></table>;
}

export function FilePreview({ file }: { file: ConversationFile }) {
  const { url, blob, error } = useFileBlob(file, 64 * 1024 * 1024);
  const { preview, openZoom } = useImagePreview();
  const name = fileName(file);
  const ext = name.split(".").pop()!.toLowerCase();
  const [source, setSource] = useState(Boolean(file.line));
  const toggle = isMarkdownPath(file.path) || /^(html?|xhtml|csv|tsv)$/.test(ext);
  const [body, setBody] = useState<React.ReactNode>();
  useEffect(() => {
    if (!blob || !url) return;
    let active = true;
    const fail = () => setBody("無法播放或解碼，請下載原檔");
    if (blob.type.startsWith("image/")) setBody(<button title="查看大圖" onClick={() => openZoom(url, name)}><img src={url} alt={name} onError={fail}/></button>);
    else if (ext === "pdf") setBody(<Pdf key={url} blob={blob}/>);
    else if (/^(mp4|webm|mov|m4v|ogv)$/.test(ext)) setBody(<video src={url} controls playsInline onError={fail}/>);
    else if (/^(mp3|wav|m4a|ogg|opus|aac|flac)$/.test(ext)) setBody(<audio src={url} controls onError={fail}/>);
    else void documentContent(blob, file, ext, source).then(view => { if (active) setBody(view); })
      .catch(err => { if (active) setBody(String(err.message)); });
    return () => { active = false; };
  }, [url, blob, file, ext, name, openZoom, source]);
  return <div className="file-preview">
    <header><span className="truncate flex-1" title={file.path}>{name}</span>
      {toggle && <button onClick={() => setSource(!source)}>{source ? "預覽" : "原始碼"}</button>}
      <button title="下載原檔" onClick={() => void download(file, blob)}><Download/></button></header>
    <article>{error || (url && body) || "讀取中…"}</article>{preview}
  </div>;
}
