const byExtension: Record<string, string> = Object.fromEntries(([
  ["file-image", "png jpg jpeg gif webp svg bmp ico avif heic"],
  ["file-text", "md mdx markdown txt log pdf doc docx rtf ppt pptx"],
  ["file-json", "json jsonc json5 jsonl"],
  ["file-spreadsheet", "csv tsv xls xlsx ods"],
  ["file-archive", "zip 7z rar gz tgz tar xz zst"],
  ["file-audio", "mp3 wav m4a ogg flac opus aac"],
  ["file-video", "mp4 mov webm mkv avi m4v"],
  ["file-terminal", "sh bash zsh ps1 bat cmd"],
  ["file-cog", "toml yaml yml ini env conf cfg lock"],
  ["file-code-2", "ts tsx js jsx mjs cjs rs py go c h cc cpp hpp cs java kt swift rb php lua vue svelte html htm css scss sql xml"],
] as const).flatMap(([icon, extensions]) => extensions.split(" ").map(extension => [extension, icon])));

/** The Lucide icon for a file name. `file_icon` in native/client-core/src/file_icons.rs is the same list. */
export function fileIconName(name: string): string {
  const dot = name.lastIndexOf(".");
  return (dot >= 0 && byExtension[name.slice(dot + 1).toLowerCase()]) || "file";
}
