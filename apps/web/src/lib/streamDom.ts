export const inkFadeMs = 280;
const inkClass = "stream-ink";

const isInk = (node: Node) => node instanceof HTMLElement && node.className === inkClass;
const isSoft = (node: Node) => node.nodeType !== Node.ELEMENT_NODE || isInk(node);

function patchAttributes(old: Element, next: Element) {
  for (const { name } of [...old.attributes]) if (!next.hasAttribute(name)) old.removeAttribute(name);
  for (const { name, value } of [...next.attributes]) if (old.getAttribute(name) !== value) old.setAttribute(name, value);
}

/**
 * Updates `parent` to match `next`, starting at child `from`. Elements keep their
 * identity so entry animations, loaded images and text selection survive.
 */
export function patchChildren(parent: Node, next: Node, from = 0): void {
  let old: ChildNode | null = parent.childNodes[from] ?? null;
  for (const node of [...next.childNodes]) {
    if (!isSoft(node)) {
      while (old && isSoft(old)) {
        const stale: ChildNode = old;
        old = old.nextSibling;
        stale.remove();
      }
    } else if (!old || !isSoft(old)) {
      parent.insertBefore(node, old);
      continue;
    }
    if (!old) {
      parent.appendChild(node);
      continue;
    }
    const current: ChildNode = old;
    old = old.nextSibling;
    if (current.isEqualNode(node)) continue;
    if (current.nodeName !== node.nodeName) current.replaceWith(node);
    else if (current.nodeType === Node.ELEMENT_NODE) {
      patchAttributes(current as Element, node as Element);
      patchChildren(current, node);
    } else current.nodeValue = node.nodeValue;
  }
  while (old) {
    const stale: ChildNode = old;
    old = old.nextSibling;
    stale.remove();
  }
}

/** Keeps the birth time of unchanged text and stamps whatever was inserted. */
export function trackInk(before: string, births: number[], after: string, now: number): number[] {
  const limit = Math.min(before.length, after.length);
  let head = 0;
  while (head < limit && before[head] === after[head]) head++;
  let tail = 0;
  while (tail < limit - head && before[before.length - 1 - tail] === after[after.length - 1 - tail]) tail++;
  return [
    ...births.slice(0, head),
    ...new Array<number>(after.length - head - tail).fill(now),
    ...births.slice(before.length - tail),
  ];
}

/** Wraps text that is still fading in. Returns false once everything is opaque. */
export function applyInk(root: Node, births: number[], now: number): boolean {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const texts: Text[] = [];
  while (walker.nextNode()) texts.push(walker.currentNode as Text);
  let offset = 0;
  let fading = false;
  for (const text of texts) {
    const start = offset;
    const { data } = text;
    offset += data.length;
    if (!data.trim() || !births.slice(start, offset).some(birth => now - birth < inkFadeMs)) continue;
    fading = true;
    const parts = document.createDocumentFragment();
    for (let i = 0; i < data.length; ) {
      const birth = births[start + i];
      const fresh = now - birth < inkFadeMs;
      let end = i + 1;
      while (end < data.length && (fresh ? births[start + end] === birth : now - births[start + end] >= inkFadeMs)) end++;
      const chunk = data.slice(i, end);
      if (fresh) {
        const span = document.createElement("span");
        span.className = inkClass;
        const progress = Math.max(0, now - birth) / inkFadeMs;
        span.style.opacity = (1 - (1 - progress) ** 2).toFixed(3);
        span.textContent = chunk;
        parts.append(span);
      } else parts.append(chunk);
      i = end;
    }
    text.replaceWith(parts);
  }
  return fading;
}

function lastInk(root: Element): Node | null {
  for (let node = root.lastChild; node; node = node.previousSibling) {
    if (node.nodeType === Node.TEXT_NODE) {
      if (node.nodeValue?.trim()) return node;
    } else if (node instanceof Element) {
      if (/^(?:IMG|HR|BUTTON|FIGURE)$/.test(node.nodeName) || isInk(node)) return node;
      if (node.classList.contains("chat-markdown-codeblock")) {
        const code = node.querySelector("pre code")!;
        return code.lastChild ?? code;
      }
      if (node.nodeName === "A" || (node.nodeName === "CODE" && node.parentNode?.nodeName !== "PRE")) return node;
      const found = lastInk(node);
      if (found) return found;
    }
  }
  return null;
}

/** Puts the dot where the next character will appear. */
export function placeDot(root: Element, dot: HTMLElement): void {
  const last = lastInk(root);
  if (!last) root.append(dot);
  else if (last.nodeName === "CODE" && !last.hasChildNodes()) last.appendChild(dot);
  else (last as ChildNode).after(dot);
}
