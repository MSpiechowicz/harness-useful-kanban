/**
 * A small Markdown reader for descriptions, specs and comments. It turns text into tokens that
 * `Markdown.svelte` draws element by element, so no HTML string is ever built from the text.
 *
 * Supported: paragraphs (a single line break is a break, as on GitHub), headings, bullet, numbered and task
 * lists (nested), block quotes, fenced code, horizontal rules, `code`, **bold**, *italic*, ~~strike~~ and
 * links. A link is only made for an http, https or mailto address; any other target stays plain text. An image
 * (`![alt](/api/attachments/7)`) is only made for an uploaded attachment of this daemon; any other image stays text.
 */

export type Inline =
  | { type: 'text'; text: string }
  | { type: 'code'; text: string }
  | { type: 'strong'; children: Inline[] }
  | { type: 'em'; children: Inline[] }
  | { type: 'del'; children: Inline[] }
  | { type: 'link'; href: string; children: Inline[] }
  | { type: 'image'; src: string; alt: string }
  | { type: 'break' };

export interface ListItem {
  /** Set for a task-list item (`- [ ]`, `- [x]`). */
  checked?: boolean;
  blocks: Block[];
}

export type Block =
  | { type: 'paragraph'; inline: Inline[] }
  | { type: 'heading'; level: 1 | 2 | 3 | 4 | 5 | 6; inline: Inline[] }
  | { type: 'list'; ordered: boolean; start: number; items: ListItem[] }
  | { type: 'code'; lang: string; text: string }
  | { type: 'quote'; blocks: Block[] }
  | { type: 'rule' };

/** Block quotes and lists nest at most this deep; deeper text is read as plain text, so input cannot exhaust the stack. */
const MAX_BLOCK_DEPTH = 8;
const MAX_INLINE_DEPTH = 6;
const LINK_PROTOCOLS = new Set(['http:', 'https:', 'mailto:']);
/** The one address an image may load from: an attachment the daemon stored (`POST /api/attachments`). */
const ATTACHMENT_SRC = /^\/api\/attachments\/\d{1,15}$/;

/**
 * Every pattern below is written so that it cannot backtrack: a line of 20,000 characters is read in one
 * pass. (`s` lets `.` take a line separator, which would otherwise make the tail of a pattern fail and retry.)
 */
const FENCE_OPEN = /^ {0,3}(`{3,}|~{3,})/;
const HEADING = /^ {0,3}(#{1,6})(?:\s+([\s\S]*))?$/;
const QUOTE = /^ {0,3}>/;
const LIST_ITEM = /^( *)([-*+]|\d{1,9}[.)])( +|$)(.*)$/s;
const TASK = /^\[([ xX])\] +(.*)$/s;
/** A bare address: bounded, so a run of rejected candidates costs linear time, not quadratic. */
const BARE_URL = /https?:\/\/[^\s<>]{1,2048}/iy;

/** Work allowed per character of the source; text past it is shown as plain text instead of being parsed. */
const WORK_PER_CHARACTER = 32;
const WORK_FLOOR = 10_000;

interface Budget {
  left: number;
}

function createBudget(size: number): Budget {
  return { left: WORK_FLOOR + WORK_PER_CHARACTER * size };
}

/** Takes `amount` from the budget; false once it is spent. */
function spend(budget: Budget, amount: number): boolean {
  budget.left -= amount;

  return budget.left >= 0;
}

/** The address of a link when it may be linked: an absolute http, https or mailto URL; otherwise null. */
export function safeHref(raw: string): string | null {
  const text = raw.trim();

  if (text === '' || /[\s<>]/.test(text)) {
    return null;
  }

  try {
    const url = new URL(text);

    return LINK_PROTOCOLS.has(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}

/** The address of a link to a web page: like `safeHref`, but http and https only. */
export function safeWebHref(raw: string): string | null {
  const href = safeHref(raw);

  return href !== null && !href.startsWith('mailto:') ? href : null;
}

export function parseMarkdown(source: string): Block[] {
  const lines = source.replaceAll('\r\n', '\n').replaceAll('\r', '\n').split('\n');

  return parseBlocks(lines, 0, createBudget(source.length));
}

function indentOf(line: string): number {
  return line.length - line.trimStart().length;
}

function isBlank(line: string): boolean {
  return line.trim() === '';
}

function startsList(line: string, interrupting: boolean): boolean {
  const match = LIST_ITEM.exec(line);

  if (!match || match[1].length > 3 || match[4] === '') {
    return false;
  }

  // Only a bullet or "1." may cut a paragraph short, so "In 2024. We" stays one paragraph.
  return !interrupting || /^([-*+]|1[.)])$/.test(match[2]);
}

/** The opening of a fenced code block: a run of three or more backticks or tildes, then an info string. */
function readFence(line: string): { marker: string; lang: string } | null {
  const open = FENCE_OPEN.exec(line);

  if (!open) {
    return null;
  }

  const info = line.slice(open[0].length);

  // The info string of a fence cannot hold a backtick.
  if (info.includes('`')) {
    return null;
  }

  return { marker: open[1], lang: /^\s*(\S*)/.exec(info)![1] };
}

/** A line of three or more `-`, `*` or `_` (one kind), with spaces between them allowed. */
function isRule(line: string): boolean {
  let position = 0;

  while (position < 3 && line[position] === ' ') {
    position += 1;
  }

  const marker = line[position];

  if (marker !== '-' && marker !== '*' && marker !== '_') {
    return false;
  }

  let count = 0;

  for (; position < line.length; position += 1) {
    if (line[position] === marker) {
      count += 1;
    } else if (line[position] !== ' ') {
      return false;
    }
  }

  return count >= 3;
}

/** The text of a heading without its closing `##` run. */
function headingText(raw: string): string {
  const text = raw.trimEnd();
  let end = text.length;

  while (end > 0 && text[end - 1] === '#') {
    end -= 1;
  }

  if (end > 0 && end < text.length && /\s/.test(text[end - 1])) {
    return text.slice(0, end).trimEnd();
  }

  return text;
}

function startsBlock(line: string): boolean {
  return readFence(line) !== null || HEADING.test(line) || isRule(line) || QUOTE.test(line) || startsList(line, true);
}

/** The lines as plain paragraphs, for text that is past the work budget. */
function plainParagraphs(lines: string[]): Block[] {
  const blocks: Block[] = [];
  let inline: Inline[] = [];

  for (const line of lines) {
    if (isBlank(line)) {
      if (inline.length > 0) {
        blocks.push({ type: 'paragraph', inline });
        inline = [];
      }

      continue;
    }

    if (inline.length > 0) {
      inline.push({ type: 'break' });
    }

    inline.push({ type: 'text', text: line.trim() });
  }

  if (inline.length > 0) {
    blocks.push({ type: 'paragraph', inline });
  }

  return blocks;
}

function parseBlocks(lines: string[], depth: number, budget: Budget): Block[] {
  // Nested blocks read their lines again, so every pass over the lines is paid for.
  let size = lines.length;

  for (const line of lines) {
    size += line.length;
  }

  if (!spend(budget, size)) {
    return plainParagraphs(lines);
  }

  const blocks: Block[] = [];
  let index = 0;

  while (index < lines.length) {
    const line = lines[index];

    if (isBlank(line)) {
      index += 1;
      continue;
    }

    const fence = readFence(line);

    if (fence) {
      const marker = fence.marker;
      const body: string[] = [];

      index += 1;

      while (index < lines.length && !closesFence(lines[index], marker)) {
        body.push(lines[index]);
        index += 1;
      }

      index += 1; // The closing fence; an unclosed one runs to the end.
      blocks.push({ type: 'code', lang: fence.lang, text: body.join('\n') });
      continue;
    }

    const heading = HEADING.exec(line);

    if (heading) {
      const text = headingText(heading[2] ?? '');
      const level = heading[1].length as 1 | 2 | 3 | 4 | 5 | 6;

      blocks.push({ type: 'heading', level, inline: parseInline(text, 0, budget) });
      index += 1;
      continue;
    }

    if (isRule(line)) {
      blocks.push({ type: 'rule' });
      index += 1;
      continue;
    }

    if (QUOTE.test(line) && depth < MAX_BLOCK_DEPTH) {
      const inner: string[] = [];

      while (index < lines.length && QUOTE.test(lines[index])) {
        inner.push(lines[index].replace(/^ {0,3}> ?/, ''));
        index += 1;
      }

      blocks.push({ type: 'quote', blocks: parseBlocks(inner, depth + 1, budget) });
      continue;
    }

    if (startsList(line, false) && depth < MAX_BLOCK_DEPTH) {
      const list = readList(lines, index, depth, budget);

      blocks.push(list.block);
      index = list.next;
      continue;
    }

    const paragraph: string[] = [line];

    index += 1;

    while (index < lines.length && !isBlank(lines[index]) && !startsBlock(lines[index])) {
      paragraph.push(lines[index]);
      index += 1;
    }

    blocks.push({ type: 'paragraph', inline: parseLines(paragraph, budget) });
  }

  return blocks;
}

function closesFence(line: string, marker: string): boolean {
  const text = line.trim();

  return text.length >= marker.length && text === marker[0].repeat(text.length);
}

/** Joins the lines of a paragraph, a break between each. */
function parseLines(lines: string[], budget: Budget): Inline[] {
  const inline: Inline[] = [];

  lines.forEach((line, position) => {
    if (position > 0) {
      inline.push({ type: 'break' });
    }

    inline.push(...parseInline(line.trim(), 0, budget));
  });

  return inline;
}

interface ListRead {
  block: Block;
  next: number;
}

/** Reads one list starting at `start`: items of one kind at one indent, each with its nested lines. */
function readList(lines: string[], start: number, depth: number, budget: Budget): ListRead {
  const first = LIST_ITEM.exec(lines[start])!;
  const ordered = /\d/.test(first[2]);
  const baseIndent = first[1].length;
  const items: { checked?: boolean; lines: string[] }[] = [];
  let index = start;

  while (index < lines.length) {
    const line = lines[index];
    const match = LIST_ITEM.exec(line);

    if (match && match[1].length <= baseIndent + 1 && match[4] !== '') {
      if (/\d/.test(match[2]) !== ordered) {
        break;
      }

      const task = TASK.exec(match[4]);

      items.push({
        ...(task ? { checked: task[1] !== ' ' } : {}),
        lines: [task ? task[2] : match[4]],
      });
      index += 1;
      continue;
    }

    if (items.length === 0) {
      break;
    }

    if (isBlank(line)) {
      // A blank line keeps the list going only when the next line that has text still belongs to it. That
      // line is the same for the whole run of blank lines, so the run is decided at once.
      let following = index + 1;

      while (following < lines.length && isBlank(lines[following])) {
        following += 1;
      }

      if (!continuesList(lines[following], ordered, baseIndent)) {
        break;
      }

      for (; index < following; index += 1) {
        items[items.length - 1].lines.push('');
      }

      continue;
    }

    if (indentOf(line) > baseIndent) {
      items[items.length - 1].lines.push(line.slice(Math.min(indentOf(line), baseIndent + 2)));
      index += 1;
      continue;
    }

    // A flush-left line that starts a new block ends the list; otherwise it continues the item's paragraph.
    if (startsBlock(line)) {
      break;
    }

    items[items.length - 1].lines.push(line);
    index += 1;
  }

  const numberStart = ordered ? Number.parseInt(first[2], 10) : 1;

  return {
    block: {
      type: 'list',
      ordered,
      start: numberStart,
      items: items.map((item) => ({
        ...(item.checked === undefined ? {} : { checked: item.checked }),
        blocks: parseBlocks(item.lines, depth + 1, budget),
      })),
    },
    next: index,
  };
}

/** Whether the line after a blank one is still part of a list: nested content, or the next item of the same kind. */
function continuesList(following: string | undefined, ordered: boolean, baseIndent: number): boolean {
  if (following === undefined) {
    return false;
  }
  if (indentOf(following) > baseIndent) {
    return true;
  }

  const match = LIST_ITEM.exec(following);

  return match !== null && match[1].length <= baseIndent + 1 && match[4] !== '' && /\d/.test(match[2]) === ordered;
}

const ESCAPABLE = /[\\`*_{}[\]()#+\-.!~|<>]/;

function wordChar(char: string | undefined): boolean {
  return char !== undefined && /[\p{L}\p{N}]/u.test(char);
}

function spaceChar(char: string | undefined): boolean {
  return char !== undefined && /\s/.test(char);
}

/**
 * Searches in one line of inline text. Every answer is remembered, so a text full of markers that never
 * close is scanned once and not once per marker.
 */
interface Scanner {
  /** The index of the next `needle` from `from`, or -1. */
  indexOf(needle: string, from: number): number;
  /** The index of the marker that closes a span of `marker` whose content starts at `innerStart`, or -1. */
  closerOf(marker: string, innerStart: number): number;
  /** The index of the `]` that closes the `[` at `open`, or -1. */
  bracketEnd(open: number): number;
}

function createScanner(text: string): Scanner {
  const searches = new Map<string, { from: number; found: number }>();
  const settled = new Map<string, Map<number, number>>();
  let brackets: Map<number, number> | null = null;

  function indexOf(needle: string, from: number): number {
    const last = searches.get(needle);

    // The answer of an earlier search still holds when no occurrence lies between the two starts.
    if (last && last.from <= from && (last.found === -1 || last.found >= from)) {
      return last.found;
    }

    const found = text.indexOf(needle, from);

    searches.set(needle, { from, found });

    return found;
  }

  /**
   * Walks from `first` to the first position `skipTo` accepts (it returns null), searching again from each
   * place it returns. The outcome is remembered for every position passed, so no walk is ever repeated.
   */
  function settle(key: string, marker: string, first: number, skipTo: (end: number) => number | null): number {
    let memo = settled.get(key);

    if (!memo) {
      memo = new Map();
      settled.set(key, memo);
    }

    const visited: number[] = [];
    let end = first;

    while (end !== -1) {
      const known = memo.get(end);

      if (known !== undefined) {
        end = known;
        break;
      }

      const resume = skipTo(end);

      if (resume === null) {
        break;
      }

      visited.push(end);
      end = indexOf(marker, resume);
    }

    for (const position of visited) {
      memo.set(position, end);
    }

    return end;
  }

  function closerOf(marker: string, innerStart: number): number {
    const char = marker[0];
    let end = indexOf(marker, innerStart);

    // A single marker must not stop at the first half of a double one (`*a **b** c*`).
    if (marker.length === 1) {
      end = settle(`${marker}:run`, marker, end, (position) => (text[position + 1] === char ? position + 2 : null));
    }

    // An empty span has no content to close.
    if (end === innerStart) {
      end = indexOf(marker, end + 1);
    }

    return settle(`${marker}:end`, marker, end, (position) => {
      const spaceBefore = spaceChar(text[position - 1]);
      const wordAfter = char === '_' && wordChar(text[position + marker.length]);

      return spaceBefore || wordAfter ? position + 1 : null;
    });
  }

  function bracketEnd(open: number): number {
    if (brackets === null) {
      brackets = matchBrackets(text);
    }

    return brackets.get(open) ?? -1;
  }

  return { indexOf, closerOf, bracketEnd };
}

/** Pairs every `[` with its `]` in one pass; a backslash escapes the character after it. */
function matchBrackets(text: string): Map<number, number> {
  const ends = new Map<number, number>();
  const open: number[] = [];

  for (let position = 0; position < text.length; position += 1) {
    if (text[position] === '\\') {
      position += 1;
    } else if (text[position] === '[') {
      open.push(position);
    } else if (text[position] === ']') {
      const start = open.pop();

      if (start !== undefined) {
        ends.set(start, position);
      }
    }
  }

  return ends;
}

export function parseInline(text: string, depth: number, budget: Budget = createBudget(text.length)): Inline[] {
  if (!spend(budget, text.length)) {
    return text === '' ? [] : [{ type: 'text', text }];
  }

  const scanner = createScanner(text);
  const out: Inline[] = [];
  let plain = '';
  let index = 0;

  function flush(): void {
    if (plain !== '') {
      out.push({ type: 'text', text: plain });
      plain = '';
    }
  }

  function push(node: Inline): void {
    flush();
    out.push(node);
  }

  while (index < text.length) {
    const char = text[index];

    if (char === '\\' && index + 1 < text.length && ESCAPABLE.test(text[index + 1])) {
      plain += text[index + 1];
      index += 2;
      continue;
    }

    if (char === '`') {
      let runEnd = index;

      while (text[runEnd] === '`') {
        runEnd += 1;
      }

      const run = text.slice(index, runEnd);
      const end = scanner.indexOf(run, runEnd);

      if (end > runEnd) {
        push({ type: 'code', text: text.slice(runEnd, end).trim() });
        index = end + run.length;
        continue;
      }

      plain += run;
      index = runEnd;
      continue;
    }

    if (char === '!' && text[index + 1] === '[') {
      const image = readImage(text, index, scanner);

      if (image) {
        push(image.node);
        index = image.next;
        continue;
      }
    }

    if (depth < MAX_INLINE_DEPTH) {
      const span = readSpan(text, index, depth, scanner, budget);

      if (span) {
        push(span.node);
        index = span.next;
        continue;
      }

      if (char === '[') {
        const link = readLink(text, index, depth, scanner, budget);

        if (link) {
          push(link.node);
          index = link.next;
          continue;
        }
      }
    }

    if ((char === 'h' || char === 'H') && !wordChar(text[index - 1])) {
      const url = readBareUrl(text, index, budget);

      if (url) {
        push({ type: 'link', href: url.href, children: [{ type: 'text', text: url.shown }] });
        index += url.shown.length;
        continue;
      }
    }

    plain += char;
    index += 1;
  }

  flush();

  return out;
}

interface Read {
  node: Inline;
  next: number;
}

/** `**bold**`, `__bold__`, `*italic*`, `_italic_` and `~~strike~~` at `index`, when they close. */
function readSpan(text: string, index: number, depth: number, scanner: Scanner, budget: Budget): Read | null {
  const char = text[index];

  if (char !== '*' && char !== '_' && char !== '~') {
    return null;
  }

  const double = text[index + 1] === char;

  if (char === '~' && !double) {
    return null;
  }

  const marker = double ? char + char : char;
  const innerStart = index + marker.length;
  const intraword = char === '_' && wordChar(text[index - 1]);

  if (intraword || text[innerStart] === undefined || /\s/.test(text[innerStart])) {
    return null;
  }

  const end = scanner.closerOf(marker, innerStart);

  if (end === -1) {
    return null;
  }

  const children = parseInline(text.slice(innerStart, end), depth + 1, budget);
  const next = end + marker.length;

  if (char === '~') {
    return { node: { type: 'del', children }, next };
  }

  return { node: { type: double ? 'strong' : 'em', children }, next };
}

/** `[label](address)`: linked when the address is allowed, otherwise left as the text that was written. */
function readLink(text: string, index: number, depth: number, scanner: Scanner, budget: Budget): Read | null {
  const labelEnd = scanner.bracketEnd(index);

  if (labelEnd === -1 || text[labelEnd + 1] !== '(') {
    return null;
  }

  const close = scanner.indexOf(')', labelEnd + 2);

  if (close === -1) {
    return null;
  }

  const raw = text.slice(index, close + 1);
  const href = safeHref(text.slice(labelEnd + 2, close));

  if (href === null) {
    return { node: { type: 'text', text: raw }, next: close + 1 };
  }

  const label = text.slice(index + 1, labelEnd);

  return { node: { type: 'link', href, children: parseInline(label, depth + 1, budget) }, next: close + 1 };
}

/** `![alt](/api/attachments/7)`: an image only when its address is an uploaded attachment; otherwise null. */
function readImage(text: string, index: number, scanner: Scanner): Read | null {
  const labelEnd = scanner.bracketEnd(index + 1);

  if (labelEnd === -1 || text[labelEnd + 1] !== '(') {
    return null;
  }

  const close = scanner.indexOf(')', labelEnd + 2);

  if (close === -1) {
    return null;
  }

  const src = text.slice(labelEnd + 2, close).trim();

  if (!ATTACHMENT_SRC.test(src)) {
    return null;
  }

  const alt = text.slice(index + 2, labelEnd).replace(/\\(.)/g, '$1');

  return { node: { type: 'image', src, alt }, next: close + 1 };
}

/**
 * A bare `https://…` address: the link text drops trailing punctuation and an unmatched `)`. Each candidate's scan is
 * charged to the budget, so text crowded with rejected candidates stops being searched for addresses.
 */
function readBareUrl(text: string, index: number, budget: Budget): { href: string; shown: string } | null {
  if (budget.left < 0) {
    return null;
  }

  BARE_URL.lastIndex = index;

  const match = BARE_URL.exec(text);

  if (!match || !spend(budget, match[0].length)) {
    return null;
  }

  let end = match[0].length;
  let unclosed = 0;

  for (const char of match[0]) {
    if (char === '(') {
      unclosed += 1;
    } else if (char === ')') {
      unclosed -= 1;
    }
  }

  // `unclosed` stays below zero while there are more `)` than `(`.
  for (;;) {
    const last = match[0][end - 1];

    if (last === ')' && unclosed < 0) {
      unclosed += 1;
    } else if (!/[.,;:!?'"*_~]/.test(last)) {
      break;
    }

    end -= 1;
  }

  const shown = match[0].slice(0, end);
  const href = safeHref(shown);

  return href === null ? null : { href, shown };
}
