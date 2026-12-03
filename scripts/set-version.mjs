// Sets the app version in tauri.conf.json, Cargo.toml and package.json.
//   npm run set-version 4.5.12
import { readFileSync, writeFileSync } from 'node:fs';
import { join, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const v = process.argv[2];
if (!/^\d+\.\d+\.\d+$/.test(v || '')) { console.error('Usage: npm run set-version 4.5.12'); process.exit(1); }
const conf = join(root, 'src-tauri', 'tauri.conf.json');
const c = JSON.parse(readFileSync(conf, 'utf8')); c.version = v; writeFileSync(conf, JSON.stringify(c, null, 2) + '\n');
const cargo = join(root, 'src-tauri', 'Cargo.toml');
writeFileSync(cargo, readFileSync(cargo, 'utf8').replace(/^version = "[^"]+"/m, `version = "${v}"`));
const pkg = join(root, 'package.json');
const p = JSON.parse(readFileSync(pkg, 'utf8')); p.version = v; writeFileSync(pkg, JSON.stringify(p, null, 2) + '\n');
console.log('Version set to ' + v + ' in tauri.conf.json, Cargo.toml and package.json.');
