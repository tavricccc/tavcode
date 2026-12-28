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

async function documentContent(blob: Blob, path: string, ext: string) {
  const { archivePreview, delimited } = await import("../lib/documentPreview");
  const bytes = new Uint8Array(await blob.arrayBuffer());
  if (/^(docx|xlsx|pptx|odt|ods|odp|zip|docm|xlsm|pptm)$/.test(ext)) {
    return archivePreview(bytes, ext).map((part,i) => <section key={i}><h4>{part.title}</h4>
      {part.rows ? table(part.rows) : <pre>{part.text}</pre>}</section>);
  }
  const utf16 = bytes[0] === 255 && bytes[1] === 254 ? "utf-16le" : bytes[0] === 254 && bytes[1] === 255 ? "utf-16be" : "";
  if (!utf16 && bytes.subarray(0,8192).includes(0)) throw Error("無法預覽此二進位格式，請下載原檔");
  const text = new TextDecoder(utf16 || "utf-8").decode(bytes.subarray(0, 1024 * 1024));
  return <>{bytes.length > 1024 * 1024 && <p>只顯示前 1 MB</p>}
    {ext === "csv" || ext === "tsv" ? <><p>最多 500 列、100 欄</p>{table(delimited(text, ext === "csv" ? "," : "\t"))}</> :
      isMarkdownPath(path) ? <div className="chat-markdown" dangerouslySetInnerHTML={{ __html: renderMarkdown(text) }}/> :
      <pre>{text}</pre>}</>;
}

function table(rows: string[][]) {
  return <table><tbody>{rows.map((row,i) => <tr key={i}>{row.map((cell,j) => <td key={j}>{cell}</td>)}</tr>)}</tbody></table>;
}

export function FilePreview({ file }: { file: ConversationFile }) {
  const { url, blob, error } = useFileBlob(file, 64 * 1024 * 1024);
  const { preview, openZoom } = useImagePreview();
  const name = fileName(file);
  const ext = name.split(".").pop()!.toLowerCase();
  const [body, setBody] = useState<React.ReactNode>();
  useEffect(() => {
    if (!blob || !url) return;
    let active = true;
    const fail = () => setBody("無法播放或解碼，請下載原檔");
    if (blob.type.startsWith("image/")) setBody(<button title="查看大圖" onClick={() => openZoom(URL.createObjectURL(blob), name)}><img src={url} alt={name} onError={fail}/></button>);
    else if (ext === "pdf") setBody(<Pdf key={url} blob={blob}/>);
    else if (/^(mp4|webm|mov|m4v|ogv)$/.test(ext)) setBody(<video src={url} controls playsInline onError={fail}/>);
    else if (/^(mp3|wav|m4a|ogg|opus|aac|flac)$/.test(ext)) setBody(<audio src={url} controls onError={fail}/>);
    else void documentContent(blob, file.path, ext).then(view => { if (active) setBody(view); })
      .catch(err => { if (active) setBody(String(err.message)); });
    return () => { active = false; };
  }, [url, blob, file.path, ext, name, openZoom]);
  return <div className="file-preview">
    <header><span className="truncate flex-1" title={file.path}>{name}</span>
      <button title="下載原檔" onClick={() => void download(file)}><Download/></button></header>
    <article>{error || (url && body) || "讀取中…"}</article>{preview}
  </div>;
}
