// Builds dist/ (the app's web content) from the tool HTML in tool/.
//
//   node scripts/prepare-ui.mjs                      uses the newest Program_mapping_v*.html in tool/
//   node scripts/prepare-ui.mjs path/to/tool.html    uses that file
//
// It makes four small changes to a copy of the tool and leaves the original untouched:
//   1. swaps the Google Fonts links for bundled fonts, so the app works offline;
//   2. loads desktop-bridge.js before the tool's own script;
//   3. lets readFolderHandle turn a remembered folder back into a working handle;
//   4. replaces the browser wording on the folder panel.
// It stops with an error if the tool's code has changed so a step no longer applies.
import { readFileSync, writeFileSync, mkdirSync, rmSync, cpSync, readdirSync, existsSync } from 'node:fs';
import { join, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const toolDir = join(root, 'tool');
const dist = join(root, 'dist');

function newestTool() {
  const ver = f => (f.match(/v(\d+)\.(\d+)\.(\d+)/) || []).slice(1).map(Number);
  const files = readdirSync(toolDir).filter(f => /^Program_mapping_v[\d.]+\.html$/i.test(f));
  if (!files.length) throw new Error('No Program_mapping_v*.html file found in tool/.');
  files.sort((a, b) => { const x = ver(a), y = ver(b); for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] - y[i]; return 0; });
  return join(toolDir, files[files.length - 1]);
}

const src = process.argv[2] ? resolve(process.argv[2]) : newestTool();
if (!existsSync(src)) throw new Error('Tool file not found: ' + src);
let html = readFileSync(src, 'utf8');

function replaceOnce(label, find, repl) {
  const n = typeof find === 'string' ? html.split(find).length - 1 : (html.match(find) || []).length;
  if (n !== 1) throw new Error(`prepare-ui: step "${label}" expected 1 match, found ${n}. The tool's code has changed; update scripts/prepare-ui.mjs.`);
  html = html.replace(find, repl);
}

// 1 and 2. Fonts and bridge.
replaceOnce('fonts', /<link rel="preconnect" href="https:\/\/fonts\.googleapis\.com">\s*<link href="https:\/\/fonts\.googleapis\.com\/css2[^"]*" rel="stylesheet">/,
  '<!-- Desktop app build: fonts are bundled for offline use, and desktop-bridge.js gives the tool native Save and folder dialogs. -->\n' +
  '<link rel="stylesheet" href="fonts/fonts.css">\n<script src="desktop-bridge.js"></script>');
html = html.replace(/<link rel="preconnect" href="https:\/\/fonts\.gstatic\.com"[^>]*>\s*/g, '');

// 3. Remembered folders.
replaceOnce('readFolderHandle',
  "    db.close();\n    return handle;\n  }catch(err){\n    console.warn('Stored folder settings could not be restored.', err);",
  "    db.close();\n    return window.__pmRehydrate ? window.__pmRehydrate(handle) : handle;\n  }catch(err){\n    console.warn('Stored folder settings could not be restored.', err);");

// 4. Folder panel wording (the bridge also sets this at start-up).
replaceOnce('folder hint',
  'Folder selection uses the browser File System Access feature in Google Chrome or Microsoft Edge. The browser may request one-time permission when a folder is selected or restored.',
  'In the desktop app, Select / change folder opens the Windows folder dialog. The app remembers each folder you choose and can only read and write inside the folders and files you pick.');

rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });
writeFileSync(join(dist, 'index.html'), html);
cpSync(join(root, 'ui-assets'), dist, { recursive: true });
const v = (src.match(/v(\d+\.\d+\.\d+)/) || [])[1] || '?';
console.log(`prepare-ui: built dist/ from ${src.replace(root + '/', '').replace(root + '\\', '')} (tool v${v}).`);

// The installer version comes from src-tauri/tauri.conf.json. Warn when it lags the tool.
try {
  const conf = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
  if (v !== '?' && conf.version !== v) {
    console.warn(`prepare-ui: WARNING tauri.conf.json version is ${conf.version} but the tool is v${v}. Run: npm run set-version ${v}`);
  }
} catch (e) { /* not fatal */ }
