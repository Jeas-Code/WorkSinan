import type { TodoItem } from "./types";

export type LinkedTodo = TodoItem & { taskId: string; status: string };

// 与 workspace::extract_todos 保持一致，front matter 结尾之后的换行算正文第一行。
function bodyStart(text: string) {
  const end = text.startsWith("---\n") ? text.indexOf("\n---", 4) : -1;
  return end === -1 ? 0 : end + 4;
}

export function selectTodos(text: string, items: TodoItem[], start?: number, end?: number) {
  if (start == null || end == null || start === end) return items;
  const normalized = text.replace(/\r\n/g, "\n");
  const offset = bodyStart(normalized);
  const first = normalized.slice(offset, start).split("\n").length;
  const last = normalized.slice(offset, end - 1).split("\n").length;
  return end <= offset ? [] : items.filter(item => item.line >= first && item.line <= last);
}

export function linkFor(item: TodoItem, links: LinkedTodo[]) {
  return links.find(link => link.line === item.line && link.text === item.text);
}

export function checkCompleted(text: string, links: LinkedTodo[]) {
  const normalized = text.replace(/\r\n/g, "\n");
  const offset = bodyStart(normalized);
  const skipped: LinkedTodo[] = [];
  let line = 0;
  let changed = 0;
  const pending = new Map(links.filter(l => l.status === "done").map(l => [l.line, l]));
  const header = normalized.slice(0, offset);
  const rawOffset = header.length + (text.startsWith("---\r\n") ? header.split("\n").length - 1 : 0);
  const body = text.slice(rawOffset).split("\n").map(source => {
    const match = pending.get(++line);
    if (!match) return source;
    pending.delete(line);
    const row = /^(\s*[-*] \[)([ xX])\](.*)$/.exec(source.replace(/\r$/, ""));
    if (!row || row[3].trim() !== match.text) {
      skipped.push(match);
      return source;
    }
    if (row[2] !== " ") return source;
    changed++;
    return source.replace("[ ]", "[x]");
  }).join("\n");
  return { content: text.slice(0, rawOffset) + body, changed, skipped: [...skipped, ...pending.values()] };
}
