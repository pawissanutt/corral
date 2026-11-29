import { test, expect } from 'bun:test';
import { chmodSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { readHostSpec } from './spec.ts';

test('accept only private launcher files, literal argv and bound worker identities', () => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'corral-acp-spec-')));
  const path = join(dir, 'spec.json');
  const v = { version: 1, dir, cwd: dir, socket: join(dir,'host.sock'), role: 'build', sessionId: 'B-1',
    profile: 'agy', interaction: 'attended', options: {}, argv: ['agent', '{literal}', '$HOME'] };
  const write = (spec: unknown) => writeFileSync(path, JSON.stringify(spec), { mode: 0o600 });
  try {
    write(v);
    expect(readHostSpec(path).argv).toEqual(v.argv);
    symlinkSync(path, join(dir,'link'));
    expect(() => readHostSpec(join(dir,'link'))).toThrow();
    chmodSync(path,0o644);
    expect(() => readHostSpec(path)).toThrow();
    chmodSync(path,0o600);
    write({ ...v, role: 'worker' });
    expect(() => readHostSpec(path)).toThrow();
    write({ ...v, binding: { task:'T-001', run:'R-1' } });
    expect(() => readHostSpec(path)).toThrow();
    const binding = { task: 'T-001', run: 'R-1', root: dir, actor: 'agent', initialSha256: 'a'.repeat(64) };
    const worker = { ...v, role: 'worker', binding, activationToken: 'b'.repeat(64), instanceId: 'generation' };
    write(worker);
    const spec = readHostSpec(path);
    expect(spec.binding).toEqual(binding);
    expect(Object.isFrozen(spec.binding)).toBe(true);
    for (const invalid of [{ ...worker, instanceId: undefined }, { ...worker, activationToken: undefined },
      { ...worker, binding: { ...binding, actor: 'owner' } }, { ...worker, binding: { ...binding, root: 'relative' } },
      { ...worker, binding: { ...binding, run: 'r'.repeat(73) } }, { ...worker, binding: { ...binding, env: {} } }]) {
      write(invalid);
      expect(() => readHostSpec(path)).toThrow();
    }
    for (const role of ['reviewer', 'automation']) {
      write({ ...worker, role });
      expect(() => readHostSpec(path)).toThrow(/isolation/);
    }
  } finally { rmSync(dir, { recursive:true, force:true }); }
});
