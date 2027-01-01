import { transform } from 'esbuild-wasm';
import { copyFile, mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { basename, join, resolve } from 'node:path';

const root = resolve(import.meta.dir, '..');
const out = join(root, 'dist-tv');
const raw = join(root, 'dist-tv.tmp');
/** Samsung's and LG's sets of 2020. */
const OLDEST = 'chrome68';

await rm(raw, { recursive: true, force: true });
const built = Bun.spawnSync(['bunx', 'expo', 'export', '--platform', 'web', '--output-dir', raw], { cwd: root, env: { ...process.env, EXPO_TV: '1', EXPO_UNSTABLE_METRO_OPTIMIZE_GRAPH: '1', EXPO_UNSTABLE_TREE_SHAKING: '1' }, stdio: ['ignore', 'inherit', 'inherit'] });
if (!built.success) process.exit(1);

const scripts = join(raw, '_expo/static/js/web');
const chunks = await readdir(scripts);
if (chunks.length !== 1) throw new Error(`One script was expected, not ${chunks.join(', ')}`);

await rm(out, { recursive: true, force: true });
await mkdir(join(out, 'assets'), { recursive: true });

/** Makers' tools leave out folders named node_modules, and a file has no root folder to start from. */
let code = await readFile(join(scripts, chunks[0]!), 'utf8');
for (const [address] of new Map([...code.matchAll(/(?<=["'(])\/assets\/[^"'()\\ ]+/g)].map((found) => [found[0], found]))) {
  const name = basename(address);
  await copyFile(join(raw, decodeURIComponent(address)), join(out, 'assets', name));
  code = code.replaceAll(address, `assets/${name}`);
}
const small = await transform(code, { target: OLDEST, minify: true, legalComments: 'none' });
await writeFile(join(out, 'app.js'), small.code);
await writeFile(join(out, 'polyfills.js'), (await transform(await readFile(join(import.meta.dir, 'polyfills.js'), 'utf8'), { target: OLDEST, minify: true })).code);
await copyFile(join(import.meta.dir, 'index.html'), join(out, 'index.html'));
await rm(raw, { recursive: true, force: true });
console.log(`${out}: app.js ${Math.round(small.code.length / 1024)} KB, ${(await readdir(join(out, 'assets'))).length} assets`);
process.exit(0);
