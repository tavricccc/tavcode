import { strFromU8, unzipSync } from "fflate";

export type Section = { title: string; text?: string; rows?: string[][] };

export function archivePreview(data: Uint8Array, ext: string): Section[] {
  const names: string[] = [];
  let size = 0;
  const files = unzipSync(data, { filter(entry) {
    if (names.length >= 10000) throw Error("壓縮檔項目過多");
    names.push(entry.name);
    if (ext === "zip" || !/^(word\/document|ppt\/slides\/slide\d+|xl\/(worksheets\/sheet\d+|sharedStrings)|content)\.xml$/.test(entry.name)) return false;
    size += entry.originalSize;
    if (size > 12 * 1024 * 1024) throw Error("文件解壓後過大");
    return true;
  } });
  if (ext === "zip") return [{ title: names.length + " 個項目", text: names.join("\n") }];
  function xml(name: string) {
    const raw = strFromU8(files[name]);
    if (/<!DOCTYPE/i.test(raw)) throw Error("不支援此文件結構");
    const doc = new DOMParser().parseFromString(raw, "application/xml");
    if (doc.querySelector("parsererror")) throw Error("文件格式錯誤");
    return doc;
  }
  const nodes = (root: Document | Element, tag: string) => [...root.getElementsByTagNameNS("*", tag)];
  const shared = "xl/sharedStrings.xml";
  const strings = files[shared] ? nodes(xml(shared), "si").map(node => node.textContent || "") : [];
  const parts = Object.keys(files).filter(name => name !== shared).sort((a,b) => a.localeCompare(b, "en", {numeric:true}));
  if (!parts.length) throw Error("無法讀取文件內容");
  return parts.map((name, index) => {
    const doc = xml(name);
    if (name.startsWith("xl/")) {
      const rows = nodes(doc, "row").slice(0, 500).map(row => {
        const cells: string[] = [];
        for (const cell of nodes(row, "c")) {
          const col = cell.getAttribute("r")?.match(/^[A-Z]+/)?.[0];
          const i = col ? [...col].reduce((n,c) => n * 26 + c.charCodeAt(0) - 64, 0) - 1 : cells.length;
          if (i >= 100) continue;
          const value = nodes(cell, "v")[0]?.textContent ?? cell.textContent ?? "";
          cells[i] = cell.getAttribute("t") === "s" ? strings[Number(value)] || "" : value;
        }
        return Array.from(cells, v => v || "");
      });
      return { title: "工作表 " + (index + 1) + " · 最多 500 列、100 欄", rows };
    }
    const text = nodes(doc, "p").map(p => p.textContent).join("\n");
    return { title: name.startsWith("ppt/") ? "投影片 " + (index + 1) : "文件文字", text };
  });
}

export function delimited(text: string, delimiter: string) {
  const rows: string[][] = [];
  let row: string[] = [], value = "", quoted = false;
  for (let i = 0; i <= text.length && rows.length < 500; i++) {
    const c = text[i];
    if (c === '"') {
      if (quoted && text[i+1] === '"') { value += '"'; i++; }
      else quoted = !quoted;
    } else if (!c || (!quoted && (c === delimiter || c === "\n"))) {
      if (row.length < 100) row.push(value.replace(/\r$/, ""));
      value = "";
      if (c !== delimiter) { rows.push(row); row = []; }
    } else value += c;
  }
  return rows;
}
