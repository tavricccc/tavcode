export type FileRefKind = "file" | "image" | "folder";

export interface ParsedFileRef {
  path: string;
  name: string;
  ext: string;
  image: boolean;
  kind: FileRefKind;
  isKnownExtensionless: boolean;
  hasFileScheme: boolean;
  line?: number;
  endLine?: number;
  lines: string;
}

const KNOWN_EXTENSIONLESS_FILES = new Set([
  "makefile",
  "dockerfile",
  "containerfile",
  "vagrantfile",
  "gemfile",
  "rakefile",
  "procfile",
  "justfile",
  "brewfile",
  "license",
  "licence",
  "readme",
  "changelog",
  "authors",
  "contributors",
  "notice",
  "copying",
  "cmakelists",
  "hosts",
  ".gitignore",
  ".gitattributes",
  ".gitmodules",
  ".editorconfig",
  ".dockerignore",
  ".npmrc",
  ".env",
]);

const IMAGE_EXT = /^(png|jpe?g|gif|bmp|webp|svg|ico|avif)$/;
const LINE_SUFFIX = /(?:#L?|:)(\d+)(?:[-–]L?(\d+)|:\d+)?$/i;

export function parseFileRef(raw: string, label = ""): ParsedFileRef | undefined {
  let value = raw.trim().replace(/\\/g, "/");
  let hasFileScheme = false;
  if (/^file:\/\//i.test(value)) {
    hasFileScheme = true;
    value = value.slice(7);
    if (/^localhost\//i.test(value)) value = value.slice(9);
    else if (!value.startsWith("/")) return;
  }
  if (/^\/(?:[a-z]:(?:\/|$)|~\/)/i.test(value)) value = value.slice(1);
  if (!value || /^\/\/|^[a-z][\w+.-]+:|^[a-z]:(?!\/|$)|^#/i.test(value)) return;
  const line = value.match(LINE_SUFFIX) ?? label.match(LINE_SUFFIX);
  const withoutLine = value.replace(LINE_SUFFIX, "");
  try {
    value = decodeURIComponent(withoutLine.replace(/%(?![a-f\d]{2})/gi, "%25")).replace(/\\/g, "/");
  } catch {
    return;
  }
  if (!value || /^\/\/|[\0\r\n]/.test(value)) return;
  // `C:/…` and `src/.../a.rs` stand for "some path" and lead nowhere.
  if (/…|(?:^|\/)\.{3,}(?:\/|$)/.test(value)) return;

  const isWinRoot = /^[a-z]:\/?$/i.test(value);
  const isPosixRoot = value === "/";
  const hadTrailingSlash = !isWinRoot && !isPosixRoot && value.endsWith("/");
  if (isWinRoot) {
    value = value.endsWith("/") ? value : value + "/";
  } else if (!isPosixRoot) {
    value = value.replace(/\/+$/, "");
  }
  if (!value || value === "." || value === "..") return;

  const name = isPosixRoot || isWinRoot ? value : value.split("/").pop();
  if (!name) return;

  const lowerName = name.toLowerCase();
  const isKnownExtensionless = KNOWN_EXTENSIONLESS_FILES.has(lowerName);
  const hasSlash = value.includes("/");
  const dotIdx = name.lastIndexOf(".");
  const rawExt = !hadTrailingSlash && !isWinRoot && !isPosixRoot && dotIdx > 0
    ? name.slice(dotIdx + 1).toLowerCase()
    : "";
  const ext = /^[a-z0-9]{1,12}$/.test(rawExt) ? rawExt : "";

  if (!hasSlash && !hadTrailingSlash && !ext && !isKnownExtensionless) return;

  const image = Boolean(ext && IMAGE_EXT.test(ext));
  const lineNum = Number(line?.[1]) || undefined;
  const endLineNum = Number(line?.[2]) || undefined;
  const kind: FileRefKind = lineNum
    ? (image ? "image" : "file")
    : (hadTrailingSlash || isWinRoot || isPosixRoot)
      ? "folder"
      : image
        ? "image"
        : (ext || isKnownExtensionless)
          ? "file"
          : "folder";

  return {
    path: value,
    name,
    ext,
    image,
    kind,
    isKnownExtensionless,
    hasFileScheme,
    line: lineNum,
    endLine: endLineNum,
    lines: line ? " · L" + line[1] + (line[2] ? "–" + line[2] : "") : "",
  };
}

/**
 * Parses an inline code span (`` `...` ``) as a file or folder reference while
 * avoiding false positives on slash commands (`/plan`) or property accesses (`a.b`).
 */
export function parseCodespanFileRef(raw: string): ParsedFileRef | undefined {
  const trimmed = raw.trim();
  if (!trimmed || /[\r\n]/.test(trimmed)) return;
  if (!/^file:\/\//i.test(trimmed) && /(?:=>|===|!==|&&|\|\||[;{}]|\(\)$)/.test(trimmed)) return;
  const file = parseFileRef(trimmed);
  if (!file) return;
  if (file.hasFileScheme || file.isKnownExtensionless || file.line) return file;
  if (/^[a-z]:\//i.test(file.path)) return file;
  if (file.path.startsWith("/")) {
    // Reject single-segment slash commands like `/plan` unless trailing slash or extension.
    if (trimmed.endsWith("/") || file.ext || /^\/[^/\s]+\/[^/\s]/.test(file.path)) return file;
    return;
  }
  // `owner/name` without a file extension is far more often a model
  // (`deepseek/deepseek-v3.2`), a repository or a branch than a folder.
  if (/^(?!(?:\.{1,2}|~)\/)[^/]+\/[^/]+$/.test(file.path) && /^\d*$/.test(file.ext) && !/[\\/]$/.test(trimmed)) return;
  if (/^(?:\.{1,2}\/|[^/\s]+\/)/.test(file.path)) return file;
  if (/^[^/\s\\]+[\\/]$/.test(trimmed)) return file;
  return;
}

// Bare paths in plain text: file:// URIs, Windows drive paths, ~/ paths, explicit ./ or ../ paths,
// and POSIX paths with >=2 segments or a file extension (avoids slash commands like /plan).
// Explorer copies paths in double quotes, where they may hold spaces.
export const bareFilePattern =
  /"(?:[a-z]:[\\/]|~[\\/]|\/(?!\/)(?=[^"\r\n]*\/))[^"<>|?*\r\n]+"|(?<![\w:/])(?:file:\/\/\/[^\s<>"'`，。；、：！？「」『』（）()]+|[a-z]:[\\/][^\s<>"'`，。；、：！？「」『』（）()]+|(?:\.{1,2}|~)[\\/][^\s<>"'`，。；、：！？「」『』（）()]+|\/(?:[^\s<>"'`，。；、：！？「」『』（）()/]+\/)+[^\s<>"'`，。；、：！？「」『』（）()/]*|\/[^\s<>"'`，。；、：！？「」『』（）()/]+\.[a-z0-9]{1,12}(?:(?:#L?|:)\d+(?:[-–]L?\d+|:\d+)?)?)(?=$|[\s,.;，。；、：！？「」『』（）)])/gi;

/** Trims trailing sentence punctuation from a bare regex match without breaking paths or line suffixes. */
export function cleanBareFileMatch(raw: string): string {
  if (raw.startsWith('"')) return raw.slice(1, -1);
  // `C:/a/...` is no path at all, rather than the folder in front of the dots.
  if (/[\\/]\.{3,}$/.test(raw)) return raw;
  return trimTrailingProse(raw).replace(/[.,;，。；）)]+$/, "");
}

/** Paths in plain text, with the span of text each one takes up. */
export function bareFiles(text: string): { start: number; end: number; path: string }[] {
  return [...text.matchAll(bareFilePattern)].map((match) => {
    const path = cleanBareFileMatch(match[0]);
    const start = match.index;
    return { start, path, end: start + (match[0].startsWith('"') ? match[0].length : path.length) };
  });
}

/**
 * Drops Chinese prose typed right after a bare path, as in `C:/projects裡面所有專案`.
 * Names that start in Chinese or keep an extension after it (`report報告.pdf`) stay whole.
 * Keep in step with `trim_trailing_prose` in `native/project_paths.rs`.
 */
function trimTrailingProse(path: string): string {
  const start = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1;
  const name = path.slice(start);
  for (const match of name.matchAll(/(?<=[a-z0-9])[\u3000-\u9fff\uf900-\ufaff\uff00-\uffef]/gi)) {
    const head = name.slice(0, match.index);
    const tail = name.slice(match.index);
    if (!/\.[a-z0-9]/i.test(tail) && (/^[\x00-\x7f]*$/.test(head) || head.includes("."))) {
      return path.slice(0, start + match.index);
    }
  }
  return path;
}
