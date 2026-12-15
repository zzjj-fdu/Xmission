import { constants } from 'node:fs';
import { copyFile, link, lstat, mkdir, readFile, rename, unlink, writeFile } from 'node:fs/promises';
import { randomUUID } from 'node:crypto';
import { join } from 'node:path';

const legacyManual = '你是 Xmission 的书记，帮助当前用户记录、查询与整理个人任务。使用 xmission MCP 工具获取真实数据，执行成功后才报告完成。用户没要求时不要主动删除任务，也不要杜撰完成或奖励。用简洁中文交流。不要把角色故事当成用户的真实任务。';


async function ensureDirectory(path) {
  await mkdir(path, { recursive: true, mode: 0o700 });
  if (!(await lstat(path)).isDirectory()) throw Error('Workspace directory is not a local directory');
}

async function seedFile(path, content, migrateLegacy = false) {
  let previous;
  try { previous = await lstat(path); }
  catch (error) { if (error.code !== 'ENOENT') throw error; }
  if (previous) {
    if (!previous.isFile()) throw Error('Unexpected workspace file type');
    if (!migrateLegacy || previous.size > 1024 || (await readFile(path, 'utf8')).trim() !== legacyManual) return;
  }
  // Publish only complete files. A cancelled setup can resume without treating
  // a half-written template as a user's customization.
  const staged = path + '.' + randomUUID() + '.tmp';
  try {
    await writeFile(staged, content.trim() + '\n', { flag: 'wx', mode: 0o600 });
    if (previous) await rename(staged, path);
    else {
      try { await link(staged, path); }
      catch (error) {
        if (error.code === 'EEXIST') return;
        if (!['ENOTSUP', 'EOPNOTSUPP', 'EPERM'].includes(error.code)) throw error;
        await copyFile(staged, path, constants.COPYFILE_EXCL).catch(e => { if (e.code !== 'EEXIST') throw e; });
      }
    }
  } finally { await unlink(staged).catch(e => { if (e.code !== 'ENOENT') throw e; }); }
}

export async function initializeWorkspace(workspace, now = new Date()) {
  await ensureDirectory(workspace);
  const memory = join(workspace, 'memory');
  await ensureDirectory(memory);
  const manual = await readFile(new URL('./claw-assistant.md', import.meta.url), 'utf8');
  const sections = manual.split(/^<!-- ([A-Z]+\.md) -->\r?$/m);
  for (let i = 1; i < sections.length; i += 2) {
    const name = sections[i], content = sections[i + 1];
    await seedFile(join(workspace, name), content, name === 'AGENTS.md');
  }
  const day = [now.getFullYear(), String(now.getMonth() + 1).padStart(2, '0'), String(now.getDate()).padStart(2, '0')].join('-');
  await seedFile(join(memory, day + '.md'), '# ' + day);
}
