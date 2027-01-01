import { cpSync, existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve, sep } from 'node:path';
import config from '../app.config';

const SETS = {
  samsung: { manifest: 'config.xml', script: '$WEBAPIS/webapis/webapis.js', version: /(<widget [^>]*?\bversion=")[^"]*/ },
  lg: { manifest: 'appinfo.json', script: '', version: /("version": ")[^"]*/ },
};

export function pack(from: string, to: string) {
  const web = resolve(from);
  const out = resolve(to);
  if (!existsSync(join(web, 'index.html'))) throw new Error(`There is no index.html in ${web}. Export the web build first.`);
  if (`${out}${sep}`.startsWith(`${web}${sep}`)) throw new Error('The app folders cannot go inside the exported folder.');
  const page = readFileSync(join(web, 'index.html'), 'utf8');
  return Object.entries(SETS).map(([name, set]) => {
    const app = join(out, name);
    const own = join(import.meta.dir, name);
    rmSync(app, { recursive: true, force: true });
    cpSync(web, app, { recursive: true });
    for (const file of readdirSync(own)) cpSync(join(own, file), join(app, file));
    const manifest = join(app, set.manifest);
    writeFileSync(manifest, readFileSync(manifest, 'utf8').replace(set.version, `$1${config.version}`));
    if (set.script) writeFileSync(join(app, 'index.html'), page.replace('<head>', () => `<head><script src="${set.script}"></script>`));
    return app;
  });
}

if (import.meta.main) {
  const [from, to] = process.argv.slice(2);
  if (!from || !to) {
    console.error('usage: bun tv-web/pack.ts <exported web folder> <output folder>');
    process.exit(2);
  }
  for (const app of pack(from, to)) console.log(app);
}
