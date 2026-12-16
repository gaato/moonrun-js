import { spawnSync } from 'node:child_process';
import { describe, expect, it } from 'vitest';
import {
  differenceFingerprint,
  type ExpectedDifference,
  isJscPanicDifference,
  jscStderr,
  matchExpectedDifferences,
  rustPanicHeader,
  unorderedResults,
  validateExpectedDifferences,
} from '../../scripts/comparison.ts';

const block = (lines: string[]): string =>
  `----- BEGIN MOON TEST RESULT -----\n${lines.join('\n')}\n----- END MOON TEST RESULT -----\n`;
const a = '{"type":"result","file":"signal_test.mbt","index":0,"message":""}';
const b = '{"type":"result","file":"signal_test.mbt","index":1,"message":""}';

describe('suite comparisons', () => {
  it('keeps numbers equal to the PID outside Rust main-thread panic headers', () => {
    const trace =
      "thread 'main' (248) panicked at crates/moonrun/src/runtime/mod.rs:349:13:\n    at inner[stamp=248]\n248";
    expect(rustPanicHeader(trace, 248)).toBe(trace.replace('(248)', '(<pid>)'));
    expect(rustPanicHeader(trace, 249)).toBe(trace);
    expect(rustPanicHeader('guest (248)', 248)).toBe('guest (248)');
  });

  it('matches only the pinned JSC panic on stdout with the same frame count', () => {
    const id = 'outcomes/test-execute-trap';
    const record = (trace: string) =>
      block([
        JSON.stringify({
          type: 'result',
          file: 'main_test.mbt',
          index: 0,
          message: `RuntimeError: unreachable\n    at ${trace}`,
          outcome: 'panic',
        }),
      ]);
    const ref = record('wasm://wasm/<D1>:wasm-function[0]:0x64');
    const bun = record('unknown');
    expect(isJscPanicDifference(id, ref, bun)).toBe(true);
    expect(isJscPanicDifference('other', ref, bun)).toBe(false);
    expect(isJscPanicDifference(id, record('arbitrary'), bun)).toBe(false);
    for (const other of [
      `${bun}extra`,
      record('unknown\n    at unknown'),
      record('something else'),
      bun.replace('unreachable', 'different'),
      bun.replace('panic', 'error'),
      bun.replace('main_test', 'other'),
      bun.replace('"index":0', '"index":1'),
      bun.replace('{', 'invalid {'),
    ]) {
      expect(isJscPanicDifference(id, ref, other)).toBe(false);
    }
  });

  it('orders only upstream helper build summaries, retaining names and counts', () => {
    const artifact = (name: string) =>
      `Artifacts:\n  moonbitlang/async_test_programs/${name}  native  <root>/_build/test_programs/native/debug/build/moonbitlang/async_test_programs/${name}/${name}.exe\n`;
    const a = artifact('cat');
    const b = artifact('filter');
    expect(unorderedResults(a + b)).toBe(unorderedResults(b + a));
    expect(unorderedResults(a + a)).not.toBe(unorderedResults(a));
    expect(unorderedResults(a + b)).not.toBe(unorderedResults(a + artifact('sleep')));
    expect(unorderedResults('hello\nworld\n')).not.toBe(unorderedResults('world\nhello\n'));
    // A helper's summary written between the lines of the runner's protocol block.
    const record = '{"type":"result","file":"run_test.mbt","index":0,"message":""}';
    const split = `----- BEGIN MOON TEST RESULT -----\n${a}${record}\n----- END MOON TEST RESULT -----\n`;
    expect(unorderedResults(split)).toBe(unorderedResults(a + block([record])));
    expect(unorderedResults(split)).not.toBe(unorderedResults(block([record])));
  });

  it('sorts records within protocol blocks, preserving multiplicity and other output', () => {
    expect(unorderedResults(block([a, b]))).toBe(unorderedResults(block([b, a])));
    expect(unorderedResults(block([a]) + block([b]))).toBe(unorderedResults(block([b, a])));
    expect(unorderedResults(block([a, a, b]))).not.toBe(unorderedResults(block([a, b])));
    expect(unorderedResults(`hello\n${block([a, b])}`)).not.toBe(
      unorderedResults(`different\n${block([b, a])}`),
    );
    expect(unorderedResults(block([a, b.replace('"message":""', '"message":"failed"')]))).not.toBe(
      unorderedResults(block([a, b])),
    );
    expect(unorderedResults(block(['arbitrary text']))).toContain('arbitrary text');
  });
  it('normalizes unavailable JSC frame information, preserving errors and frame count', () => {
    expect(jscStderr('Error: Fault\n    at __moonbit_main')).toBe(
      jscStderr('Error: Fault\n    at unknown'),
    );
    expect(jscStderr('Error: other\n    at unknown')).not.toBe(
      jscStderr('Error: Fault\n    at unknown'),
    );
    expect(jscStderr('Error\n    at f\n    at g')).not.toBe(jscStderr('Error\n    at unknown'));
  });
  it('the nested moon relay preserves its complete stdout, stderr, and failure status', () => {
    const result = spawnSync(
      'node',
      [
        'scripts/record-shim.ts',
        '--nested-moon',
        process.execPath,
        '-e',
        'process.stdout.write("out");process.stderr.write("Warning");process.stderr.write(": detail\\n");process.exitCode=7',
      ],
      { encoding: 'utf8' },
    );
    expect(result.status).toBe(7);
    expect(result.stdout).toBe('out');
    expect(result.stderr).toBe('Warning: detail\n');
  });
});

const result = (message: string, index = 0): string =>
  JSON.stringify({ type: 'result', file: 'socket_test.mbt', index, message });
const reference = result('');
const failure = result('OSError("Invalid argument")');
const entry = (divergence = 'D33'): ExpectedDifference => ({
  suite: 'async',
  invocation: 'moonbitlang/async/socket/socket.blackbox_test.wasm',
  divergence,
  tests: { 'socket_test.mbt': [0] },
  fingerprints: { wasm: differenceFingerprint(divergence, [[reference, failure]]) },
});

describe('expected suite differences', () => {
  it('accepts a D16 stderr only as pieces of its vocabulary lines, only for D16', () => {
    const panic = 'PanicError\n';
    const helper = '    at helper (<root>/main.mbt:61)\n';
    const other = '    at other (<root>/x.mbt:1)\n';
    const lock = { ...entry('D16'), stderrVocabulary: { wasm: [panic, helper, other] } };
    const root = '/work/core';
    const run = (actualStderr: string, referenceStderr = '') =>
      matchExpectedDifferences(block([reference]), block([failure]), [lock], 'wasm', {
        reference: referenceStderr,
        actual: actualStderr,
        root,
      });
    expect(run(panic + helper)).toMatchObject({ matched: [lock], stderrMatched: true });
    // Any number and order of lines; a line split around other writers' lines.
    expect(run(panic + panic + helper + other + helper).stderrMatched).toBe(true);
    expect(run(`${helper.slice(0, 9)}${panic}${other}${helper.slice(9)}`).stderrMatched).toBe(true);
    // Two open lines at once, one in three pieces.
    expect(
      run(
        `${helper.slice(0, 5)}${other.slice(0, 12)}${helper.slice(5, 12)}${other.slice(12)}${helper.slice(12)}`,
      ).stderrMatched,
    ).toBe(true);
    // A split project path escapes the <root> normalization; compare the raw paths.
    const raw = helper.replace('<root>', root);
    expect(run(`${raw.slice(0, 16)}${panic}${raw.slice(16)}`).stderrMatched).toBe(true);
    // Pieces of one physical line must spell one vocabulary line.
    expect(run(`${helper.slice(0, 9)}${other.slice(9)}`).matched).toEqual([]);
    // Anything else fails the whole entry: other text, an unfinished line, no stderr.
    expect(run(`${panic}x\n`).matched).toEqual([]);
    expect(run(`${panic}${helper.slice(0, -1)}`).matched).toEqual([]);
    expect(run(helper.replace('<root>', '/elsewhere')).matched).toEqual([]);
    expect(run('').matched).toEqual([]);
    expect(run(panic, 'reference output').matched).toEqual([]);
    const docs = '| D16 | locks |\n| D33 | TTL |';
    expect(() => validateExpectedDifferences({ node: [lock] }, docs)).not.toThrow();
    expect(() =>
      validateExpectedDifferences(
        { node: [{ ...entry(), stderrVocabulary: { wasm: [panic] } }] },
        docs,
      ),
    ).toThrow('Only D16');
    expect(() =>
      validateExpectedDifferences(
        { node: [{ ...lock, stderrReports: { wasm: [panic] } } as ExpectedDifference] },
        docs,
      ),
    ).toThrow('Unknown expected-difference field: stderrReports');
    for (const bad of [
      { 'wasm-gc': [panic] },
      { wasm: [panic, panic] },
      { wasm: [panic + helper] },
    ]) {
      expect(() =>
        validateExpectedDifferences({ node: [{ ...lock, stderrVocabulary: bad }] }, docs),
      ).toThrow('Invalid stderr vocabulary');
    }
  });

  it('matches exact test identities and messages, preserving raw unrelated output', () => {
    const expected = entry();
    const accepted = matchExpectedDifferences(
      block([reference]),
      block([failure]),
      [expected],
      'wasm',
    );
    expect(accepted.matched).toEqual([expected]);
    expect(accepted.stdout).toBe(block([reference]));
    const regression = matchExpectedDifferences(
      block([reference, result('', 1)]),
      `new output\n${block([failure, result('new failure', 1)])}`,
      [expected],
      'wasm',
    );
    expect(regression.matched).toEqual([expected]);
    expect(regression.stdout).toContain('new output');
    expect(regression.stdout).toContain('new failure');
  });
  it('does not accept changed, fixed, removed, duplicated, or unlisted test records', () => {
    for (const actual of [
      block([result('different error')]),
      block([reference]),
      '',
      block([failure, failure]),
      block([result('OSError("Invalid argument")', 1)]),
    ]) {
      const accepted = matchExpectedDifferences(block([reference]), actual, [entry()], 'wasm');
      expect(accepted.matched).toEqual([]);
      expect(accepted.stdout).toBe(actual);
    }
    expect(matchExpectedDifferences(block([reference]), block([failure]), [], 'wasm').stdout).toBe(
      block([failure]),
    );
  });
  it('requires every test in an entry to retain its expected difference', () => {
    const expected = {
      ...entry(),
      tests: { 'socket_test.mbt': [0, 1] },
      fingerprints: {
        wasm: differenceFingerprint('D33', [
          [reference, failure],
          [result('', 1), result('error', 1)],
        ]),
      },
    };
    expect(
      matchExpectedDifferences(
        block([reference, result('', 1)]),
        block([failure, result('', 1)]),
        [expected],
        'wasm',
      ).matched,
    ).toEqual([]);
  });
  it('pins D3 message text and frame count while tolerating unavailable frame labels', () => {
    const a = result('Error\n    at moonbit_fn'),
      b = result('Error\n    at unknown');
    const expected = {
      ...entry('D3'),
      fingerprints: { wasm: differenceFingerprint('D3', [[a, b]]) },
    };
    expect(matchExpectedDifferences(block([a]), block([b]), [expected], 'wasm').matched).toEqual([
      expected,
    ]);
    for (const changed of [
      'different Error\n    at unknown',
      'Error\n    at unknown\n    at unknown',
    ])
      expect(
        matchExpectedDifferences(block([a]), block([result(changed)]), [expected], 'wasm').matched,
      ).toEqual([]);
  });
  it('permits D34 port variation only when all occurrences retain the same port', () => {
    const a = result('127.0.0.1:1234 != 0.0.0.0:1234');
    const b = result('127.0.0.1:5678 != 0.0.0.0:5678');
    expect(differenceFingerprint('D34', [[reference, a]])).toBe(
      differenceFingerprint('D34', [[reference, b]]),
    );
    expect(differenceFingerprint('D34', [[reference, a]])).not.toBe(
      differenceFingerprint('D34', [[reference, result('127.0.0.1:5678 != 0.0.0.0:9999')]]),
    );
  });
  it('rejects undocumented IDs, overlapping tests, and arbitrary flaky exceptions', () => {
    const docs = '| D3 | stack |\n| D33 | TTL |\n| D39 | ctime |';
    expect(() => validateExpectedDifferences({ bun: [entry()] }, docs)).not.toThrow();
    expect(() => validateExpectedDifferences({ bun: [entry('D999')] }, docs)).toThrow(
      'Undocumented',
    );
    expect(() => validateExpectedDifferences({ bun: [entry(), entry()] }, docs)).toThrow(
      'Overlapping',
    );
    expect(() => validateExpectedDifferences({ bun: [{ ...entry(), flaky: true }] }, docs)).toThrow(
      'Only the D39',
    );
    const ctime: ExpectedDifference = {
      ...entry('D39'),
      invocation: 'moonbitlang/async/fs/fs.blackbox_test.wasm',
      tests: { 'timestamp_test.mbt': [0] },
      flaky: true,
    };
    expect(() => validateExpectedDifferences({ deno: [ctime] }, docs)).not.toThrow();
    const opened = { ...ctime, tests: { 'timestamp_test.mbt': [2] } };
    expect(() => validateExpectedDifferences({ deno: [ctime, opened] }, docs)).not.toThrow();
    // A combined entry would only match when both fail in the same run.
    expect(() =>
      validateExpectedDifferences(
        { deno: [{ ...ctime, tests: { 'timestamp_test.mbt': [0, 2] } }] },
        docs,
      ),
    ).toThrow('Only the D39');
    expect(() =>
      validateExpectedDifferences(
        { deno: [{ ...ctime, tests: { 'timestamp_test.mbt': [1] } }] },
        docs,
      ),
    ).toThrow('Only the D39');
  });
});
