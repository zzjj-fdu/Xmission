import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { initializeWorkspace } from '../src-tauri/resources/claw-workspace.mjs';
import { installerEnvironment, installPackages } from '../src-tauri/resources/claw-install.mjs';
import { versions } from '../src-tauri/resources/claw-core.mjs';

async function fixture(t) {
  const root = await mkdtemp(join(tmpdir(), 'xmission 助理-'));
  t.after(() => rm(root, { recursive:true, force:true }));
  return root;
}

test('first start, rerun and upgrade keep user notes, identity, schedule and receipts', async t => {
  const workspace = await fixture(t);
  const old = '你是 Xmission 的书记，帮助当前用户记录、查询与整理个人任务。使用 xmission MCP 工具获取真实数据，执行成功后才报告完成。用户没要求时不要主动删除任务，也不要杜撰完成或奖励。用简洁中文交流。不要把角色故事当成用户的真实任务。\r\n';
  await writeFile(join(workspace,'AGENTS.md'), old);
  const day = new Date(2026,10,9,0,10);
  await initializeWorkspace(workspace, day);
  assert.match(await readFile(join(workspace,'AGENTS.md'),'utf8'),/个人助理运行手册/);
  assert.deepEqual((await readdir(workspace)).sort(), ['AGENTS.md','IDENTITY.md','MEMORY.md','SCHEDULE.md','SOUL.md','USER.md','memory']);
  assert.deepEqual(await readdir(join(workspace,'memory')), ['2026-11-09.md']);
  for (const name of ['AGENTS.md','SOUL.md','USER.md','IDENTITY.md','MEMORY.md','SCHEDULE.md','memory/2026-11-09.md','memory/daily-sent-2026-11-09.flag']) {
    await writeFile(join(workspace,name), '用户自己的内容 ' + name);
  }
  for (const date of [day, new Date(2026,10,10)]) await initializeWorkspace(workspace,date);
  for (const name of ['AGENTS.md','SOUL.md','USER.md','IDENTITY.md','MEMORY.md','SCHEDULE.md','memory/2026-11-09.md','memory/daily-sent-2026-11-09.flag']) {
    assert.equal(await readFile(join(workspace,name),'utf8'), '用户自己的内容 ' + name);
  }
  assert.ok((await stat(join(workspace,'memory/2026-11-10.md'))).isFile());
});

test('retry after a blocked workspace file seeds missing files without losing edits', async t => {
  const workspace = await fixture(t);
  await writeFile(join(workspace,'USER.md'),'保留这个称呼');
  await mkdir(join(workspace,'SOUL.md'));
  await assert.rejects(initializeWorkspace(workspace), /file type/);
  await rm(join(workspace,'SOUL.md'), {recursive:true});
  await initializeWorkspace(workspace);
  assert.equal(await readFile(join(workspace,'USER.md'),'utf8'),'保留这个称呼');
  assert.match(await readFile(join(workspace,'SOUL.md'),'utf8'),/付款/);
});

test('npm lifecycle does not inherit model, MCP, gateway or unrelated service credentials', () => {
  const vars = installerEnvironment({Path:'example',HTTPS_PROXY:'proxy',SystemRoot:'Windows',XMISSION_MODEL_KEY:'model-secret',XMISSION_MCP_TOKEN:'mcp-secret',OPENCLAW_GATEWAY_TOKEN:'gateway-secret',AWS_SECRET_ACCESS_KEY:'cloud-secret',NODE_OPTIONS:'--inspect'});
  assert.deepEqual(Object.keys(vars).sort(),['HTTPS_PROXY','PATH','SystemRoot']);
});

test('a cancelled install, a corrupt manifest and missing entry points can recover; complete cache stays offline', async t => {
  const root = await fixture(t);
  const modules = join(root,'node_modules');
  const packages = [
    ['openclaw',versions.openclaw,'openclaw.mjs','dist/index.js'],
    ['@openclaw/gateway-client',versions.client,'dist/index.mjs'],
    ['@tencent-connect/openclaw-qqbot',versions.qqbot,'preload.cjs','dist/index.cjs','openclaw.plugin.json'],
    ['@tencent-connect/qqbot-connector',versions.connector,'dist/esm/index.js'],
    ['qrcode',versions.qr,'lib/index.js'],
  ];
  const calls = [];
  const npm = async args => {
    calls.push(args[0]);
    if (args[0] !== 'ci') return;
    for (const [name, version, ...entries] of packages) {
      const dir = join(modules,name);
      await mkdir(dir,{recursive:true});
      await writeFile(join(dir,'package.json'),JSON.stringify({version}));
      for (const entry of entries) {
        await mkdir(dirname(join(dir,entry)),{recursive:true});
        await writeFile(join(dir,entry),'fixture');
      }
    }
  };
  await assert.rejects(installPackages(root,async args=>{ if(args[0]==='ci')throw Error('cancelled'); }),/cancelled/);
  await installPackages(root,npm);
  assert.deepEqual(calls.splice(0),['install','ci']);
  await installPackages(root,npm);
  assert.deepEqual(calls,[]);
  await writeFile(join(root,'.xmission-installing'),'interrupted during npm lifecycle');
  await installPackages(root,npm);
  assert.deepEqual(calls.splice(0),['install','ci']);
  for (const [path, content] of [['openclaw/package.json','{'],['qrcode/lib/index.js','']]) {
    await writeFile(join(modules,path),content);
    await installPackages(root,npm);
    assert.deepEqual(calls.splice(0),['install','ci']);
  }
  await rm(join(modules,'@tencent-connect/openclaw-qqbot/preload.cjs'));
  await assert.rejects(installPackages(root,async()=>{}),/verification failed/);
  await installPackages(root,npm);
  assert.deepEqual(calls,['install','ci']);
});
