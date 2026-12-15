import { readFile, stat, unlink, writeFile } from 'node:fs/promises';
import { join, dirname, delimiter } from 'node:path';
import { versions } from './claw-core.mjs';

const packages = [
  ['openclaw', versions.openclaw, ['openclaw.mjs', 'dist/index.js']],
  ['@openclaw/gateway-client', versions.client, ['dist/index.mjs']],
  ['@tencent-connect/openclaw-qqbot', versions.qqbot, ['preload.cjs', 'dist/index.cjs', 'openclaw.plugin.json']],
  ['@tencent-connect/qqbot-connector', versions.connector, ['dist/esm/index.js']],
  ['qrcode', versions.qr, ['lib/index.js']],
];

export function installerEnvironment(source, node = process.execPath) {
  const keep = /^(systemroot|windir|comspec|pathext|temp|tmp|tmpdir|home|homedrive|homepath|userprofile|localappdata|appdata|programfiles(?:\(x86\))?|lang|lc_all|https?_proxy|all_proxy|no_proxy|node_extra_ca_certs|ssl_cert_file)$/i;
  const env = Object.fromEntries(Object.entries(source).filter(([key]) => keep.test(key)));
  const path = Object.entries(source).find(([key]) => key.toLowerCase() === 'path')?.[1] ?? '';
  env.PATH = dirname(node) + delimiter + path;
  return env;
}

async function complete(prefix) {
  for (const [name, version, entries] of packages) {
    const directory = join(prefix, 'node_modules', name);
    try {
      if (JSON.parse(await readFile(join(directory, 'package.json'), 'utf8')).version !== version) return false;
      for (const entry of entries) {
        const file = await stat(join(directory, entry));
        if (!file.isFile() || !file.size) return false;
      }
    } catch (error) {
      if (error instanceof SyntaxError || error.code === 'ENOENT' || error.code === 'ENOTDIR') return false;
      throw error;
    }
  }
  return true;
}

export async function installPackages(prefix, npm) {
  const marker = join(prefix,'.xmission-installing');
  const interrupted = await stat(marker).then(() => true, error => { if (error.code === 'ENOENT') return false; throw error; });
  if (!interrupted && await complete(prefix)) return;
  await writeFile(marker, 'Installation in progress\n', {mode:0o600});
  const flags = ['--prefix', prefix, '--no-audit', '--no-fund', '--prefer-offline', '--registry=https://registry.npmjs.org'];
  // A partially extracted package can have a valid manifest. npm install alone
  // considers it up to date. Reify the pinned lock into a clean dependency tree.
  await npm(['install', '--package-lock-only', '--ignore-scripts', '--save-exact', ...flags, ...packages.map(([name, version]) => name + '@' + version)]);
  await npm(['ci', ...flags]);
  if (!(await complete(prefix))) throw Error('OpenClaw component verification failed');
  await unlink(marker);
}
