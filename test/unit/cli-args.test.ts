import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll, describe, expect, it } from 'vitest';
import { expandResponseFile, parseTests } from '../../src/hosts/node/cli-args.ts';

describe('moonrun RC2 test selectors', () => {
  it('retains Unicode, colons, and the order of files and ranges', () => {
    expect(parseTests('名:a.mbt:2-5,0-1/b.mbt:8-8')).toEqual({
      ok: true,
      value: {
        file_and_index: [
          [
            '名:a.mbt',
            [
              { start: 2, end: 5 },
              { start: 0, end: 1 },
            ],
          ],
          ['b.mbt', [{ start: 8, end: 8 }]],
        ],
      },
    });
    expect(parseTests('')).toEqual({ ok: true, value: { file_and_index: [] } });
  });

  it.each(['x', 'x:0', 'x:-1', 'x:0-4294967296', 'x:1-2/'])('rejects %s', (arg) => {
    expect(parseTests(arg)).toMatchObject({
      ok: false,
      error: ['invalid MoonBit test arguments', expect.any(String)],
    });
  });
});

describe('moonrun response files', () => {
  const dir = mkdtempSync(join(tmpdir(), 'moonrun-argv-'));
  afterAll(() => rmSync(dir, { recursive: true, force: true }));

  it('expands only the leading file, handles a BOM and preserves quoted words', () => {
    const file = join(dir, 'run args');
    writeFileSync(file, "\uFEFF'@nested' \"a b.wasm\" -- 'こんにちは' ''");
    const tail = Buffer.from('@guest');
    const result = expandResponseFile([Buffer.from(`@${file}`), tail]);
    if (!result.ok) throw new Error(result.error.join('\n'));
    expect(result.value.map((arg) => Buffer.from(arg).toString())).toEqual([
      '@nested',
      'a b.wasm',
      '--',
      'こんにちは',
      '',
      '@guest',
    ]);
    expect(expandResponseFile([Buffer.from('a.wasm'), tail])).toEqual({
      ok: true,
      value: [Buffer.from('a.wasm'), tail],
    });
  });

  it('reports bad quoting and malformed UTF-8 as distinct input errors', () => {
    const file = join(dir, 'bad');
    const arg = Buffer.from(`@${file}`);
    writeFileSync(file, "'missing");
    expect(expandResponseFile([arg])).toEqual({
      ok: false,
      error: [`invalid quoting in moonrun response file ${file}`],
    });
    writeFileSync(file, Uint8Array.of(255));
    expect(expandResponseFile([arg])).toEqual({
      ok: false,
      error: [`failed to read moonrun response file ${file}`, 'stream did not contain valid UTF-8'],
    });
  });
});
