import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { parseCapabilities } from './capabilities.ts';
import { agentTemplate, createCustomization, frontMatter, listCustomizations, skillTemplate } from './customizations.ts';

test('front matter: plain, quoted and folded values', () => {
  const fm = frontMatter('---\nname: reviewer\ndescription: "Reviews: code"\nnotes: >\n  first line\n  second line\nmodel: sonnet\n---\nbody');
  assert.deepEqual(fm, { name: 'reviewer', description: 'Reviews: code', notes: 'first line second line', model: 'sonnet' });
  assert.deepEqual(frontMatter('no front matter'), {});
});

test('templates parse back to what was asked', () => {
  assert.deepEqual(frontMatter(agentTemplate('mips-reviewer', 'Reviews MIPS: carefully')), {
    name: 'mips-reviewer', description: 'Reviews MIPS: carefully', tools: 'Read, Grep, Glob', model: 'inherit',
  });
  assert.equal(frontMatter(skillTemplate('cheat-port', 'Ports cheats between game versions')).description, 'Ports cheats between game versions');
});

test('project agents and skills are created where Claude Code looks, never over an existing one', async () => {
  const cwd = await mkdtemp(join(tmpdir(), 'cds-cust-'));
  try {
    const agent = await createCustomization('agent', 'project', cwd, 'mips-reviewer', 'Reviews MIPS code');
    assert.equal(agent, join(cwd, '.claude', 'agents', 'mips-reviewer.md'));
    const skill = await createCustomization('skill', 'project', cwd, 'cheat-port', 'Ports cheats');
    assert.equal(skill, join(cwd, '.claude', 'skills', 'cheat-port', 'SKILL.md'));
    assert.match(await readFile(skill, 'utf8'), /# Cheat Port/);
    await assert.rejects(createCustomization('agent', 'project', cwd, 'mips-reviewer', 'again'), /already exists/);
    await assert.rejects(createCustomization('skill', 'project', cwd, 'Bad Name', 'x'), /lower-case/);
    await assert.rejects(createCustomization('agent', 'project', null, 'x', 'y'), /Open a folder/);
    const listed = (await listCustomizations(cwd)).filter(c => c.scope === 'project');
    assert.deepEqual(listed.map(c => `${c.kind}:${c.name}`).sort(), ['agent:mips-reviewer', 'skill:cheat-port']);
  } finally {
    await rm(cwd, { recursive: true, force: true });
  }
});

test('capabilities keep the exact model each alias runs', () => {
  const caps = parseCapabilities({
    models: [{ value: 'opus', resolvedModel: 'claude-opus-5-5', displayName: 'Opus', description: 'Opus 5.5', supportedEffortLevels: ['low', 'max'] }, { bad: true }],
    agents: [{ name: 'Explore', description: 'Search', model: 'haiku' }],
    commands: [{ name: 'montage-kit', description: 'Index (user)', argumentHint: '' }, { name: 'clear', builtin: true }],
  });
  assert.deepEqual(caps.models, [{ value: 'opus', resolvedModel: 'claude-opus-5-5', displayName: 'Opus', description: 'Opus 5.5', effortLevels: ['low', 'max'] }]);
  assert.deepEqual(caps.agents, [{ name: 'Explore', description: 'Search', model: 'haiku' }]);
  assert.deepEqual(caps.commands.map(c => [c.name, c.builtin]), [['montage-kit', false], ['clear', true]]);
});
