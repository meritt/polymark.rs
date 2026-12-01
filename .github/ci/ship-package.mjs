import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

const registry = 'https://npm.pkg.github.com';
const { TAG, NODE_AUTH_TOKEN } = process.env;
const { name, version } = JSON.parse(readFileSync('packages/npm/package.json', 'utf8'));
if (!NODE_AUTH_TOKEN || TAG !== 'v' + version) throw new Error('Missing registry token or unexpected package version');
const archive = './polymark-' + TAG + '-npm.tgz';
const integrity = 'sha512-' + createHash('sha512').update(readFileSync(archive)).digest('base64');

async function publishedIntegrity() {
  const response = await fetch(registry + '/' + name.replaceAll('/', '%2f'), {
    headers: { Authorization: 'Bearer ' + NODE_AUTH_TOKEN },
    redirect: 'error',
    signal: AbortSignal.timeout(30_000),
  });
  if (response.status === 404) return null;
  if (response.status === 401 || response.status === 403) throw new Error(`GitHub Packages denied access (HTTP ${response.status})`);
  if (response.status !== 200) throw new Error(`GitHub Packages lookup failed (HTTP ${response.status})`);
  const metadata = await response.json();
  const versions = metadata?.versions;
  if (metadata?.name !== name || !versions || typeof versions !== 'object' || Array.isArray(versions)) {
    throw new Error('Invalid registry package metadata');
  }
  if (!Object.hasOwn(versions, version)) return null;
  const recorded = versions[version];
  if (recorded?.version !== version || typeof recorded.dist?.integrity !== 'string') {
    throw new Error('Invalid registry version metadata');
  }
  return recorded.dist.integrity;
}

let recorded = await publishedIntegrity();
if (recorded === null) {
  execFileSync('npm', ['publish', archive, '--registry', registry, '--ignore-scripts'], { stdio: 'inherit' });
  recorded = await publishedIntegrity();
}
if (recorded !== integrity) {
  throw new Error('Published version differs from the verified release tarball');
}
