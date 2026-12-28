export function parseFileRef(raw: string, label = "") {
  let value = raw.trim().replace(/\\/g, "/");
  if (/^file:\/\//i.test(value)) value = value.slice(7);
  if (/^\/[a-z]:\//i.test(value)) value = value.slice(1);
  if (!value || /^\/\/|^[a-z][\w+.-]+:|^[a-z]:(?!\/)|^#/i.test(value)) return;
  const suffix = /(?:#L?|:)(\d+)(?:[-–]L?(\d+)|:\d+)?$/i;
  const line = value.match(suffix) ?? label.match(suffix);
  try {
    value = decodeURIComponent(value.replace(suffix, "").replace(/%(?![a-f\d]{2})/gi, "%25")).replace(/\\/g, "/");
  } catch { return; }
  if (!value || /^\/\/|[\0\r\n]/.test(value)) return;
  const name = value.split("/").pop();
  if (!name || (!value.includes("/") && !name.includes("."))) return;
  const ext = name.split(".").pop()!.toLowerCase();
  const image = /^(png|jpe?g|gif|bmp|webp|svg|ico|avif)$/.test(ext);
  return { path: value, name, ext, image, line: Number(line?.[1]) || undefined, endLine: Number(line?.[2]) || undefined,
    lines: line ? " · L" + line[1] + (line[2] ? "–" + line[2] : "") : "" };
}

// Bare paths are delimited by whitespace. Markdown links and code spans also support spaces.
export const bareFilePattern = /(?<![\w:/])(?:file:\/\/\/|[a-z]:[\\/]|\/)[^\s<>"'`，。；（）()]+?\.[a-z0-9]{1,12}(?:(?:#L?|:)\d+(?:[-–]L?\d+|:\d+)?)?(?=$|[\s,.;，。；）)])/gi;
