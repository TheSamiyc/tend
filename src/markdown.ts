// A small Markdown renderer for notes. It builds DOM nodes directly and never
// uses innerHTML, so nothing in a note can run as code or load anything.
// Covers: headings, paragraphs, lists, checklists ("- [ ]"), quotes, code
// blocks, rules, **bold**, *italic*, `code`, [links](https://…) and bare
// web links. Anything else shows as the text it is.
import { h } from "./dom";

export interface MarkdownOptions {
  /** A checklist item was ticked or unticked; `line` is its index in the source. */
  onToggle?: (line: number, checked: boolean) => void;
  /** A link was clicked. Only http(s) and mailto links are made into links. */
  openLink?: (url: string) => void;
}

const SAFE_LINK = /^(https?:\/\/|mailto:)/i;
const INLINE = /(`[^`\n]+`)|(\*\*[^*\n]+\*\*)|(\*[^*\s\n][^*\n]*\*)|(\b_[^_\s\n][^_\n]*_\b)|(\[[^\]\n]+\]\([^)\s]+\))|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/g;

function inline(text: string, opts: MarkdownOptions): Node[] {
  const out: Node[] = [];
  let last = 0;
  for (const m of text.matchAll(INLINE)) {
    const at = m.index ?? 0;
    if (at > last) out.push(document.createTextNode(text.slice(last, at)));
    const s = m[0];
    if (m[1]) out.push(h("code", {}, s.slice(1, -1)));
    else if (m[2]) out.push(h("strong", {}, ...inline(s.slice(2, -2), opts)));
    else if (m[3] || m[4]) out.push(h("em", {}, ...inline(s.slice(1, -1), opts)));
    else if (m[5]) {
      const close = s.indexOf("](");
      out.push(link(s.slice(1, close), s.slice(close + 2, -1), opts));
    } else out.push(link(s, s, opts));
    last = at + s.length;
  }
  if (last < text.length) out.push(document.createTextNode(text.slice(last)));
  return out;
}

function link(label: string, url: string, opts: MarkdownOptions): Node {
  if (!SAFE_LINK.test(url)) return document.createTextNode(label === url ? url : `${label} (${url})`);
  return h("a", {
    href: url, title: url, rel: "noopener noreferrer",
    onclick: (e: Event) => { e.preventDefault(); opts.openLink?.(url); },
  }, label);
}

/** Renders `src` into a `div.markdown`. */
export function renderMarkdown(src: string, opts: MarkdownOptions = {}): HTMLElement {
  const root = h("div", { class: "markdown" });
  const lines = src.replace(/\r\n?/g, "\n").split("\n");
  let para: string[] = [];
  let list: { el: HTMLElement; ordered: boolean } | null = null;
  let quote: HTMLElement | null = null;

  const flushPara = () => {
    if (!para.length) return;
    const p = h("p", {});
    para.forEach((l, i) => {
      if (i) p.append(h("br", {}));
      p.append(...inline(l, opts));
    });
    (quote ?? root).append(p);
    para = [];
  };
  const endList = () => { list = null; };
  const endQuote = () => { flushPara(); quote = null; };
  const listFor = (ordered: boolean, checklist = false) => {
    if (!list || list.ordered !== ordered) {
      flushPara();
      list = { el: h(ordered ? "ol" : "ul", { class: checklist ? "checklist" : "" }), ordered };
      (quote ?? root).append(list.el);
    }
    if (checklist) list.el.classList.add("checklist");
    return list.el;
  };

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/^\s*```/.test(line)) {
      flushPara(); endList(); endQuote();
      const code: string[] = [];
      let j = i + 1;
      while (j < lines.length && !/^\s*```/.test(lines[j])) code.push(lines[j++]);
      root.append(h("pre", {}, h("code", {}, code.join("\n"))));
      i = j;
      continue;
    }
    const q = /^\s*>\s?(.*)$/.exec(line);
    if (q) {
      if (!quote) {
        flushPara(); endList();
        quote = h("blockquote", {});
        root.append(quote);
      }
      if (q[1].trim()) para.push(q[1]); else flushPara();
      continue;
    } else if (quote) endQuote();

    if (!line.trim()) { flushPara(); endList(); continue; }
    const head = /^(#{1,6})\s+(.*)$/.exec(line);
    if (head) {
      flushPara(); endList();
      const level = Math.min(6, head[1].length + 1);
      root.append(h(`h${level}` as "h2", {}, ...inline(head[2], opts)));
      continue;
    }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) { flushPara(); endList(); root.append(h("hr", {})); continue; }
    const check = /^\s*[-*+]\s+\[( |x|X)\]\s?(.*)$/.exec(line);
    if (check) {
      const done = check[1] !== " ";
      const line_ = i;
      const box = h("input", {
        type: "checkbox", checked: done, "aria-label": check[2] || "Checklist item",
        disabled: !opts.onToggle,
        onchange: (e: Event) => opts.onToggle?.(line_, (e.currentTarget as HTMLInputElement).checked),
      });
      listFor(false, true).append(h("li", { class: `check-item${done ? " done" : ""}` },
        h("label", {}, box, h("span", {}, ...inline(check[2], opts)))));
      continue;
    }
    const bullet = /^\s*[-*+]\s+(.*)$/.exec(line);
    if (bullet) { listFor(false).append(h("li", {}, ...inline(bullet[1], opts))); continue; }
    const num = /^\s*\d+[.)]\s+(.*)$/.exec(line);
    if (num) { listFor(true).append(h("li", {}, ...inline(num[1], opts))); continue; }
    endList();
    para.push(line.trim());
  }
  flushPara();
  return root;
}

/** The source with checklist item `line` ticked or not. */
export function toggleLine(src: string, line: number, checked: boolean): string {
  const lines = src.replace(/\r\n?/g, "\n").split("\n");
  if (line < 0 || line >= lines.length) return src;
  lines[line] = lines[line].replace(/\[( |x|X)\]/, checked ? "[x]" : "[ ]");
  return lines.join("\n");
}

/** A line of plain text from a body, for lists: Markdown marks dropped. */
export function preview(body: string, skipFirst: boolean): string {
  const lines = body.split("\n").map((l) => l.replace(/^\s*(#{1,6}|[-*+]\s+\[[ xX]\]|[-*+]|\d+[.)]|>)\s*/, "").replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/[*_`]/g, "").trim())
    .filter(Boolean);
  return (skipFirst ? lines.slice(1) : lines).join(" · ").slice(0, 160);
}
