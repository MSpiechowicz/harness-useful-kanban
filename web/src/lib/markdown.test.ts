import { describe, expect, it } from 'vitest';

import { parseInline, parseMarkdown, safeHref, safeWebHref, type Block, type Inline } from './markdown';

function inline(text: string): Inline[] {
  return parseInline(text, 0);
}

function only(text: string): Block {
  const blocks = parseMarkdown(text);

  expect(blocks).toHaveLength(1);

  return blocks[0];
}

describe('parseMarkdown blocks', () => {
  it('splits paragraphs on blank lines and keeps single line breaks', () => {
    expect(parseMarkdown('one\ntwo\n\nthree')).toEqual([
      {
        type: 'paragraph',
        inline: [{ type: 'text', text: 'one' }, { type: 'break' }, { type: 'text', text: 'two' }],
      },
      { type: 'paragraph', inline: [{ type: 'text', text: 'three' }] },
    ]);
  });

  it('reads headings by level and ignores a hash without a space', () => {
    expect(only('### Title ##')).toEqual({ type: 'heading', level: 3, inline: [{ type: 'text', text: 'Title' }] });
    expect(only('#hashtag').type).toBe('paragraph');
  });

  it('reads fenced code verbatim, with its language, and runs an unclosed fence to the end', () => {
    expect(only('```ts\nconst a = *1*;\n\n  b\n```')).toEqual({
      type: 'code',
      lang: 'ts',
      text: 'const a = *1*;\n\n  b',
    });
    expect(only('```\n<script>alert(1)</script>')).toEqual({
      type: 'code',
      lang: '',
      text: '<script>alert(1)</script>',
    });
  });

  it('reads bullet, numbered and task lists', () => {
    const bullets = only('- a\n- b');

    expect(bullets).toMatchObject({ type: 'list', ordered: false });
    expect((bullets as Extract<Block, { type: 'list' }>).items).toHaveLength(2);

    expect(only('3. a\n4. b')).toMatchObject({ type: 'list', ordered: true, start: 3 });

    const tasks = only('- [ ] open\n- [x] shut') as Extract<Block, { type: 'list' }>;

    expect(tasks.items.map((item) => item.checked)).toEqual([false, true]);
    expect(tasks.items[0].blocks).toEqual([{ type: 'paragraph', inline: [{ type: 'text', text: 'open' }] }]);
  });

  it('nests a list under an item and continues an item on the next line', () => {
    const list = only('- parent\n  more\n  - child') as Extract<Block, { type: 'list' }>;

    expect(list.items).toHaveLength(1);
    expect(list.items[0].blocks.map((block) => block.type)).toEqual(['paragraph', 'list']);
  });

  it('reads block quotes, their content included', () => {
    expect(only('> quoted\n> - item')).toMatchObject({
      type: 'quote',
      blocks: [{ type: 'paragraph' }, { type: 'list' }],
    });
  });

  it('reads a horizontal rule', () => {
    expect(only('---')).toEqual({ type: 'rule' });
  });

  it('keeps deeply nested quotes from exhausting the stack', () => {
    expect(() => parseMarkdown(`${'>'.repeat(5000)} deep`)).not.toThrow();
  });
});

describe('parseInline', () => {
  it('reads code, bold, italic and strike-through', () => {
    expect(inline('a `b` **c** *d* ~~e~~')).toEqual([
      { type: 'text', text: 'a ' },
      { type: 'code', text: 'b' },
      { type: 'text', text: ' ' },
      { type: 'strong', children: [{ type: 'text', text: 'c' }] },
      { type: 'text', text: ' ' },
      { type: 'em', children: [{ type: 'text', text: 'd' }] },
      { type: 'text', text: ' ' },
      { type: 'del', children: [{ type: 'text', text: 'e' }] },
    ]);
  });

  it('keeps markers inside code and snake_case words literal', () => {
    expect(inline('`**x**` snake_case_name')).toEqual([
      { type: 'code', text: '**x**' },
      { type: 'text', text: ' snake_case_name' },
    ]);
  });

  it('leaves unclosed markers as text', () => {
    expect(inline('2 * 3 and **open')).toEqual([{ type: 'text', text: '2 * 3 and **open' }]);
  });

  it('keeps script text as plain text, never as markup', () => {
    expect(inline('<script>alert(1)</script> <img src=x onerror=y>')).toEqual([
      { type: 'text', text: '<script>alert(1)</script> <img src=x onerror=y>' },
    ]);
  });

  it('links http, https and mailto addresses', () => {
    expect(inline('[docs](https://example.com/a?b=1)')).toEqual([
      { type: 'link', href: 'https://example.com/a?b=1', children: [{ type: 'text', text: 'docs' }] },
    ]);
    expect(inline('[mail](mailto:a@example.com)')[0]).toMatchObject({ type: 'link', href: 'mailto:a@example.com' });
  });

  it.each([
    '[x](javascript:alert(1))',
    '[x](JaVaScRiPt:alert(1))',
    '[x](java\tscript:alert(1))',
    '[x](data:text/html;base64,AAAA)',
    '[x](vbscript:msgbox)',
    '[x](/relative/path)',
    '[x](//evil.example)',
  ])('does not link %s', (text) => {
    const nodes = inline(text);

    expect(nodes.some((node) => node.type === 'link')).toBe(false);
  });

  it('links a bare address without its trailing punctuation', () => {
    expect(inline('see https://example.com/x.')).toEqual([
      { type: 'text', text: 'see ' },
      { type: 'link', href: 'https://example.com/x', children: [{ type: 'text', text: 'https://example.com/x' }] },
      { type: 'text', text: '.' },
    ]);
  });

  it('does not link a bare javascript address', () => {
    expect(inline('javascript:alert(1)').some((node) => node.type === 'link')).toBe(false);
  });

  it('handles a long run of brackets in bounded time', () => {
    const started = Date.now();

    inline('['.repeat(20000));

    expect(Date.now() - started).toBeLessThan(5000);
  });
});

describe('images', () => {
  it('draws an uploaded attachment as an image', () => {
    expect(inline('![screenshot](/api/attachments/7)')).toEqual([{ type: 'image', src: '/api/attachments/7', alt: 'screenshot' }]);
    expect(inline('see ![](/api/attachments/12) here')).toEqual([
      { type: 'text', text: 'see ' },
      { type: 'image', src: '/api/attachments/12', alt: '' },
      { type: 'text', text: ' here' },
    ]);
  });

  it.each([
    '![x](https://evil.example/a.png)',
    '![x](http://127.0.0.1:4327/api/attachments/7)',
    '![x](//evil.example/a.png)',
    '![x](/api/attachments/7/../../session)',
    '![x](/api/attachments/abc)',
    '![x](/api/attachments/7?x=1)',
    '![x](data:image/png;base64,AAAA)',
    '![x](javascript:alert(1))',
  ])('does not draw %s', (text) => {
    expect(inline(text).some((node) => node.type === 'image')).toBe(false);
  });

  it('draws an attachment image inside a paragraph of the document', () => {
    expect(only('![a](/api/attachments/3)')).toEqual({
      type: 'paragraph',
      inline: [{ type: 'image', src: '/api/attachments/3', alt: 'a' }],
    });
  });
});

describe('safeHref', () => {
  it('accepts only absolute http, https and mailto addresses', () => {
    expect(safeHref('https://example.com')).toBe('https://example.com/');
    expect(safeHref('http://example.com/x')).toBe('http://example.com/x');
    expect(safeHref('mailto:a@b.c')).toBe('mailto:a@b.c');
    expect(safeHref('javascript:alert(1)')).toBeNull();
    expect(safeHref('ftp://example.com')).toBeNull();
    expect(safeHref('example.com')).toBeNull();
    expect(safeHref('https://exa mple.com')).toBeNull();
  });
});

describe('safeWebHref', () => {
  it('accepts only absolute http and https addresses', () => {
    expect(safeWebHref('https://forge.example/o/r/pull/7')).toBe('https://forge.example/o/r/pull/7');
    expect(safeWebHref('http://forge.example/pr/7')).toBe('http://forge.example/pr/7');
    expect(safeWebHref('mailto:a@b.c')).toBeNull();
    expect(safeWebHref('javascript:alert(1)')).toBeNull();
    expect(safeWebHref('//forge.example/pr/7')).toBeNull();
  });
});

// Agent comments may carry up to 20,000 characters and are parsed on the main thread, so every shape
// of hostile input has to parse in about linear time.
describe('adversarial input', () => {
  const LIMIT_MS = 150;
  const nestedList = Array.from({ length: 8 }, (_, depth) => `${'  '.repeat(depth)}- a`).join('\n');
  const cases: Record<string, string> = {
    'nested lists followed by a long run of blank lines': `${nestedList}${'\n'.repeat(19800)}${' '.repeat(16)}b`,
    'unclosed emphasis markers': '*a '.repeat(6666),
    'unclosed underscore and strike markers': '_a '.repeat(3333) + '~~a '.repeat(2500),
    'a run of opening brackets': '['.repeat(20000),
    'a run of unanswered links': '[a]('.repeat(4000),
    'a fence line ending in a backtick': `\`\`\`${'x'.repeat(19990)}\``,
    'a list marker followed by spaces and a line separator': `- ${' '.repeat(19990)}\u2028x`,
    'a heading with a long inner space run': `# a${' '.repeat(19990)}b`,
    'a heading of hashes': `# ${'#'.repeat(19990)}a`,
    'a rule-like line that never ends': `-${' '.repeat(9990)}-${' '.repeat(9990)}x`,
    'a task marker with long padding': `- [ ]${' '.repeat(19990)}\u2028x`,
    'a bare address followed by closing parentheses': `http://a.example/${')'.repeat(19980)}`,
    'a run of backtick runs of growing length': Array.from({ length: 190 }, (_, size) => '`'.repeat(size + 1)).join(' '),
    'nested block quotes': '>'.repeat(20000),
    'a long unordered list': '- a\n'.repeat(5000),
    'a run of rejected bare addresses': '^http://'.repeat(2500),
    'rejected bare addresses behind punctuation': '.https://^'.repeat(2000),
    'a long paragraph of lines': 'a *b* `c` [d](https://e.example)\n'.repeat(600),
  };

  it.each(Object.entries(cases))('parses %s quickly', (_name, text) => {
    expect(text.length).toBeLessThanOrEqual(20000);

    const started = performance.now();

    parseMarkdown(text);

    expect(performance.now() - started).toBeLessThan(LIMIT_MS);
  });

  it('parses a mix of all of them quickly', () => {
    const text = Object.values(cases)
      .map((part) => part.slice(0, 2500))
      .join('\n');
    const started = performance.now();

    parseMarkdown(text);

    expect(performance.now() - started).toBeLessThan(LIMIT_MS);
  });
});
