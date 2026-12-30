import { fileIconName } from "../lib/fileIcons";

/** Drawn by `.file-icon` in fileIcons.css, which plain HTML such as rendered Markdown also uses. */
export function FileIcon({ name, className = "" }: { name: string; className?: string }) {
  return <i className={`file-icon ${className}`} data-icon={fileIconName(name)} aria-hidden="true" />;
}
