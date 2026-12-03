/* Desktop bridge for the Program Mapping & Gap Analysis Tool (Windows app).
   Loaded in <head> before the tool's own script. It does nothing in a normal browser.

   The tool was written for Chrome and Edge. It saves workfiles, runs Auto Save and keeps the
   Teams edit lock through the browser File System Access feature, and it saves reports
   through a hidden download link. This script gives the app the same features through the
   desktop shell, so the tool's own code runs unchanged:

   1. window.showDirectoryPicker and window.showSaveFilePicker open the native Windows
      dialogs. They return folder and file "handles" with the methods the tool uses
      (getFileHandle, getFile, createWritable, removeEntry, entries, queryPermission).
      Every read and write goes through the app, which only reaches folders and files the
      user picked.
   2. Handles are remembered between sessions. The tool keeps them in IndexedDB; the copy
      read back is turned into a working handle again by window.__pmRehydrate.
   3. Downloads (Word, Markdown, CSV, SVG, PNG, ZIP) open a Save dialog that starts in the
      manual Save workfile folder, then write the file and confirm where it went.
   4. Closing the window runs a last Auto Save, warns about unsaved changes and releases a
      shared edit lock before the app exits.
   5. Web links open in the default browser.
   6. Licensing: a trial badge, the product key screen, and a lock when the trial ends. */
(function () {
  'use strict';
  var T = window.__TAURI__;
  if (!T || !T.core || typeof T.core.invoke !== 'function') return;
  var invoke = T.core.invoke;
  window.__pmDesktop = true;

  /* ---------- helpers ---------- */
  function toB64(bytes) {
    var s = '', CH = 0x8000;
    for (var i = 0; i < bytes.length; i += CH) s += String.fromCharCode.apply(null, bytes.subarray(i, i + CH));
    return btoa(s);
  }
  function fromB64(b64) {
    var s = atob(b64 || ''), out = new Uint8Array(s.length);
    for (var i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
    return out;
  }
  function sepOf(p) { return p.indexOf('\\') >= 0 && p.indexOf('/') < 0 ? '\\' : (p.indexOf('/') >= 0 ? '/' : '\\'); }
  function baseName(p) { var parts = String(p).split(/[\\/]/).filter(Boolean); return parts.length ? parts[parts.length - 1] : String(p); }
  function parentOf(p) { var i = Math.max(p.lastIndexOf('\\'), p.lastIndexOf('/')); return i > 0 ? p.slice(0, i) : p; }
  function joinPath(dir, name) {
    var n = String(name);
    if (!n || /[\\/]/.test(n) || n === '.' || n === '..') throw new TypeError('Name is not allowed: ' + n);
    var s = sepOf(dir);
    return dir.replace(/[\\/]+$/, '') + s + n;
  }
  function abortError() { return new DOMException('The user aborted a request.', 'AbortError'); }
  function notFound(name) { return new DOMException('A requested file or directory could not be found: ' + name, 'NotFoundError'); }
  var MIME = { json: 'application/json', md: 'text/markdown', csv: 'text/csv', doc: 'application/msword', html: 'text/html',
    svg: 'image/svg+xml', png: 'image/png', zip: 'application/zip', txt: 'text/plain' };
  function mimeOf(name) { var m = /\.([a-z0-9]+)$/i.exec(name || ''); return (m && MIME[m[1].toLowerCase()]) || ''; }
  function startFolder(h) {
    if (!h || !h.__pmPath) return null;
    return h.kind === 'file' ? parentOf(h.__pmPath) : h.__pmPath;
  }
  async function permission(path) { return (await invoke('fs_allowed', { path: path })) ? 'granted' : 'denied'; }

  /* ---------- handles ---------- */
  function PMFileHandle(path, name) { this.kind = 'file'; this.name = name || baseName(path); this.__pmPath = path; }
  PMFileHandle.prototype.getFile = async function () {
    var st = await invoke('fs_stat', { path: this.__pmPath });
    if (!st || st.isDir) throw notFound(this.name);
    var data = await invoke('fs_read', { path: this.__pmPath });
    return new File([fromB64(data)], this.name, { lastModified: st.modified, type: mimeOf(this.name) });
  };
  PMFileHandle.prototype.createWritable = async function (opts) {
    var parts = [];
    if (opts && opts.keepExistingData) { try { parts.push(await this.getFile()); } catch (e) { /* new file */ } }
    return new PMWritable(this, parts);
  };
  PMFileHandle.prototype.queryPermission = function () { return permission(this.__pmPath); };
  PMFileHandle.prototype.requestPermission = function () { return permission(this.__pmPath); };
  PMFileHandle.prototype.isSameEntry = async function (o) { return !!o && o.__pmPath === this.__pmPath; };

  function PMWritable(handle, parts) { this._h = handle; this._parts = parts || []; this._done = false; }
  PMWritable.prototype.write = async function (d) {
    if (this._done) throw new TypeError('The file is already closed.');
    if (d && typeof d === 'object' && d.type === 'write') d = d.data;
    else if (d && typeof d === 'object' && (d.type === 'truncate' || d.type === 'seek')) {
      if (d.type === 'truncate' && d.size === 0) this._parts = [];
      return;
    }
    if (d === undefined || d === null) return;
    this._parts.push(d);
  };
  PMWritable.prototype.truncate = async function (size) { if (!size) this._parts = []; };
  PMWritable.prototype.seek = async function () { /* writes are appended in order */ };
  PMWritable.prototype.abort = async function () { this._parts = []; this._done = true; };
  PMWritable.prototype.close = async function () {
    if (this._done) return;
    this._done = true;
    var bytes = new Uint8Array(await new Blob(this._parts).arrayBuffer());
    await invoke('fs_write', { path: this._h.__pmPath, data: toB64(bytes) });
  };

  function PMDirHandle(path, name) { this.kind = 'directory'; this.name = name || baseName(path); this.__pmPath = path; }
  PMDirHandle.prototype.getFileHandle = async function (name, opts) {
    var p = joinPath(this.__pmPath, name);
    var st = await invoke('fs_stat', { path: p });
    if (!st) {
      if (!(opts && opts.create)) throw notFound(name);
      await invoke('fs_write', { path: p, data: '' });
    } else if (st.isDir) {
      throw new DOMException(name + ' is a folder.', 'TypeMismatchError');
    }
    return new PMFileHandle(p, name);
  };
  PMDirHandle.prototype.getDirectoryHandle = async function (name) {
    var p = joinPath(this.__pmPath, name);
    var st = await invoke('fs_stat', { path: p });
    if (!st) throw notFound(name);
    if (!st.isDir) throw new DOMException(name + ' is a file.', 'TypeMismatchError');
    return new PMDirHandle(p, name);
  };
  PMDirHandle.prototype.removeEntry = async function (name) {
    await invoke('fs_remove', { path: joinPath(this.__pmPath, name) });
  };
  PMDirHandle.prototype.entries = async function* () {
    var list = await invoke('fs_list', { path: this.__pmPath });
    for (var i = 0; i < list.length; i++) {
      var e = list[i];
      yield [e.name, e.isDir ? new PMDirHandle(e.path, e.name) : new PMFileHandle(e.path, e.name)];
    }
  };
  PMDirHandle.prototype.values = async function* () { for await (var pair of this.entries()) yield pair[1]; };
  PMDirHandle.prototype.keys = async function* () { for await (var pair of this.entries()) yield pair[0]; };
  PMDirHandle.prototype[Symbol.asyncIterator] = PMDirHandle.prototype.entries;
  PMDirHandle.prototype.queryPermission = function () { return permission(this.__pmPath); };
  PMDirHandle.prototype.requestPermission = function () { return permission(this.__pmPath); };
  PMDirHandle.prototype.isSameEntry = async function (o) { return !!o && o.__pmPath === this.__pmPath; };

  /* IndexedDB keeps only the plain fields of a handle. This turns the stored copy back into a
     working handle. The tool calls it from readFolderHandle (the hook is added at build time). */
  window.__pmRehydrate = function (h) {
    if (!h || typeof h !== 'object' || !h.__pmPath) return null;
    return h.kind === 'file' ? new PMFileHandle(h.__pmPath, h.name) : new PMDirHandle(h.__pmPath, h.name);
  };

  /* ---------- pickers ---------- */
  window.showDirectoryPicker = async function (opts) {
    opts = opts || {};
    var p = await invoke('pick_folder', { title: 'Select a folder', start: startFolder(opts.startIn) });
    if (!p) throw abortError();
    return new PMDirHandle(p);
  };
  function pickerFilter(types) {
    var t = (types && types[0]) || null, exts = [];
    if (t && t.accept) Object.keys(t.accept).forEach(function (k) { [].concat(t.accept[k]).forEach(function (x) { exts.push(String(x)); }); });
    return { name: t && t.description ? t.description : 'File', exts: exts };
  }
  window.showSaveFilePicker = async function (opts) {
    opts = opts || {};
    var f = pickerFilter(opts.types);
    var p = await invoke('pick_save_file', {
      title: 'Save as', start: startFolder(opts.startIn), fileName: opts.suggestedName || 'Untitled',
      filterName: f.name, extensions: f.exts
    });
    if (!p) throw abortError();
    return new PMFileHandle(p);
  };

  /* ---------- toast ---------- */
  function toast(msg, isError) {
    var el = document.getElementById('pmDesktopToast');
    if (!el) {
      el = document.createElement('div');
      el.id = 'pmDesktopToast';
      el.setAttribute('role', 'status');
      el.style.cssText = 'position:fixed;right:18px;bottom:18px;z-index:99999;max-width:520px;padding:10px 14px;border-radius:6px;' +
        'font:500 13px/1.4 "IBM Plex Sans",Segoe UI,sans-serif;color:#fff;box-shadow:0 6px 20px rgba(0,0,0,.25);transition:opacity .3s';
      document.body.appendChild(el);
    }
    el.style.background = isError ? '#B3372A' : '#186F83';
    el.textContent = msg;
    el.style.opacity = '1';
    clearTimeout(el._t);
    el._t = setTimeout(function () { el.style.opacity = '0'; }, isError ? 8000 : 4000);
  }
  window.__pmToast = toast;

  /* ---------- downloads ---------- */
  function savedSnapshot() { try { return typeof lastSavedSnapshot === 'undefined' ? null : lastSavedSnapshot; } catch (e) { return null; } }
  function restoreSnapshot(v) { try { lastSavedSnapshot = v; } catch (e) { /* tool not loaded */ } }
  function manualFolder() { try { return typeof manualSaveDirectoryHandle === 'undefined' ? null : manualSaveDirectoryHandle; } catch (e) { return null; } }

  async function saveDownload(href, name, previous) {
    var ext = (/\.([a-z0-9]+)$/i.exec(name) || [])[1] || '';
    var label = { json: 'Program Mapping workfile', doc: 'Word document', md: 'Markdown', csv: 'CSV (Excel)', svg: 'SVG image',
      png: 'PNG image', zip: 'ZIP archive', html: 'Web page' }[ext.toLowerCase()] || 'File';
    try {
      var p = await invoke('pick_save_file', {
        title: 'Save ' + label, start: startFolder(manualFolder()), fileName: name,
        filterName: label, extensions: ext ? [ext] : []
      });
      if (!p) { if (/\.json$/i.test(name)) restoreSnapshot(previous); return; }
      var blob = await (await fetch(href)).blob();
      var bytes = new Uint8Array(await blob.arrayBuffer());
      await invoke('fs_write', { path: p, data: toB64(bytes) });
      toast('Saved ' + baseName(p) + ' to ' + parentOf(p));
    } catch (err) {
      if (/\.json$/i.test(name)) restoreSnapshot(previous);
      toast('The file could not be saved. ' + (err && err.message ? err.message : err), true);
    }
  }

  var nativeClick = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function () {
    var name = this.getAttribute('download');
    var href = this.href || '';
    if (name !== null && (href.indexOf('blob:') === 0 || href.indexOf('data:') === 0)) {
      // Capture the save state now: the tool marks a workfile as saved straight after this click.
      saveDownload(href, name || 'download', savedSnapshot());
      return;
    }
    return nativeClick.call(this);
  };

  /* ---------- links ---------- */
  document.addEventListener('click', function (e) {
    var a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
    if (!a || a.hasAttribute('download')) return;
    var href = a.getAttribute('href') || '';
    if (/^(https?:|mailto:)/i.test(href)) {
      e.preventDefault();
      invoke('open_external', { url: href }).catch(function (err) { toast(String(err), true); });
    }
  }, true);

  /* ---------- closing ---------- */
  var closing = false;
  async function handleClose() {
    if (closing) return;
    closing = true;
    try {
      try { if (typeof autoSaveHandle !== 'undefined' && autoSaveHandle && typeof performAutoSave === 'function') await performAutoSave(); } catch (e) { /* reported by the tool */ }
      var unsaved = false;
      try { unsaved = typeof hasUnsavedChanges === 'function' && hasUnsavedChanges(); } catch (e) { unsaved = false; }
      if (unsaved) {
        var ok;
        try { ok = await invoke('confirm_discard'); }
        catch (e) { ok = confirm('You have changes that are not saved in a workfile.\n\nClose the app and lose them? Select Cancel to go back and save.'); }
        if (!ok) { closing = false; return; }
      }
      try {
        if (typeof sharedSession !== 'undefined' && sharedSession && sharedSession.mode === 'edit' &&
            typeof sharedDirHandle !== 'undefined' && sharedDirHandle && typeof sharedLockName === 'function') {
          if (sharedSession.timer) clearInterval(sharedSession.timer);
          await sharedDirHandle.removeEntry(sharedLockName(sharedSession.fileName));
        }
      } catch (e) { /* the lock expires after 5 minutes */ }
    } catch (e) {
      console.warn('Close check failed.', e);
    }
    try { await invoke('close_app'); } catch (e) { closing = false; }
  }

  /* ---------- licence ----------
     The app checks the product key and the trial at start-up (lib.rs, license.rs). While the
     trial runs, a badge at the bottom left counts down the days. When the trial or a licence
     ends, the licence screen covers the tool and the app refuses file access until a valid
     key is entered. Ctrl+Shift+L opens the licence screen at any time. */
  var lic = null;
  var LIC_CSS =
    '#pmLicBadge{position:fixed;left:14px;bottom:14px;z-index:99990;display:flex;align-items:center;gap:8px;padding:6px 12px;border-radius:999px;' +
    'background:#fff;border:1px solid #186F83;color:#186F83;font:600 12.5px/1.3 "IBM Plex Sans","Segoe UI",sans-serif;box-shadow:0 3px 10px rgba(0,0,0,.12);cursor:pointer}' +
    '#pmLicBadge.soon{border-color:#b07a00;color:#7a5200;background:#fff8e6}' +
    '#pmLicBadge:hover{text-decoration:underline}' +
    '#pmLicOverlay{position:fixed;inset:0;z-index:99995;background:rgba(17,40,48,.55);display:flex;align-items:center;justify-content:center;padding:20px}' +
    '#pmLicOverlay.locked{background:rgba(17,40,48,.92)}' +
    '#pmLicPanel{background:#fff;border-radius:10px;max-width:560px;width:100%;max-height:92vh;overflow:auto;padding:24px 26px;color:#1d2b34;' +
    'font:14px/1.5 "IBM Plex Sans","Segoe UI",sans-serif;box-shadow:0 20px 60px rgba(0,0,0,.35)}' +
    '#pmLicPanel h2{margin:0 0 6px;font:600 20px/1.3 "Saira Condensed","IBM Plex Sans","Segoe UI",sans-serif;color:#186F83}' +
    '#pmLicPanel p{margin:6px 0}#pmLicPanel .pm-hint{color:#4a5e6b;font-size:12.5px}' +
    '#pmLicPanel label{display:block;font-weight:600;font-size:12.5px;margin:12px 0 4px}' +
    '#pmLicPanel input,#pmLicPanel textarea{width:100%;box-sizing:border-box;padding:8px 10px;border:1px solid #c9d3d8;border-radius:6px;font:inherit}' +
    '#pmLicPanel textarea{font-family:"IBM Plex Mono",Consolas,monospace;font-size:12.5px;resize:vertical}' +
    '#pmLicPanel .pm-row{display:flex;gap:8px;flex-wrap:wrap;margin-top:16px;align-items:center}' +
    '#pmLicPanel button{border:1px solid #186F83;background:#186F83;color:#fff;border-radius:6px;padding:8px 16px;font:600 13px "IBM Plex Sans","Segoe UI",sans-serif;cursor:pointer}' +
    '#pmLicPanel button.pm-ghost{background:#fff;color:#186F83}#pmLicPanel button.pm-danger{background:#fff;color:#B3372A;border-color:#B3372A}' +
    '#pmLicPanel button:disabled{opacity:.6;cursor:default}' +
    '#pmLicPanel .pm-msg{padding:9px 12px;border-radius:6px;margin-top:12px;font-size:13px}' +
    '#pmLicPanel .pm-msg.err{background:#fbe3df;color:#8f2a1f}#pmLicPanel .pm-msg.info{background:#fff1d6;color:#7a5200}#pmLicPanel .pm-msg.ok{background:#ddf2e6;color:#1f6b3a}' +
    '#pmLicPanel dl{display:grid;grid-template-columns:auto 1fr;gap:4px 14px;margin:12px 0}#pmLicPanel dt{color:#4a5e6b}#pmLicPanel dd{margin:0;font-weight:600}' +
    '#pmLicPanel a{color:#186F83}';

  function el(tag, attrs, text) {
    var e = document.createElement(tag);
    if (attrs) Object.keys(attrs).forEach(function (k) { if (k === 'class') e.className = attrs[k]; else e.setAttribute(k, attrs[k]); });
    if (text != null) e.textContent = text;
    return e;
  }
  function licCss() {
    if (document.getElementById('pmLicCss')) return;
    var s = el('style', { id: 'pmLicCss' }); s.textContent = LIC_CSS; document.head.appendChild(s);
  }
  function plural(n, w) { return n + ' ' + w + (n === 1 ? '' : 's'); }

  function drawBadge() {
    var b = document.getElementById('pmLicBadge');
    if (!lic || lic.state !== 'trial') { if (b) b.remove(); return; }
    if (!b) {
      b = el('button', { id: 'pmLicBadge', type: 'button', title: 'Enter a product key (Ctrl+Shift+L)' });
      b.addEventListener('click', function () { openLicence(); });
      document.body.appendChild(b);
    }
    b.className = lic.daysLeft <= 5 ? 'soon' : '';
    b.textContent = 'Free trial · ' + (lic.daysLeft <= 1 ? 'last day' : plural(lic.daysLeft, 'day') + ' left') + ' · Enter product key';
  }

  function buyLine(panel) {
    if (!lic.purchaseUrl && !lic.contactEmail) return;
    var p = el('p', { class: 'pm-hint' }, 'No key yet? ');
    if (lic.purchaseUrl) { var a = el('a', { href: lic.purchaseUrl }, 'Buy a licence'); p.appendChild(a); }
    if (lic.purchaseUrl && lic.contactEmail) p.appendChild(document.createTextNode(' or email '));
    else if (lic.contactEmail) p.appendChild(document.createTextNode('Email '));
    if (lic.contactEmail) p.appendChild(el('a', { href: 'mailto:' + lic.contactEmail }, lic.contactEmail));
    p.appendChild(document.createTextNode('.'));
    panel.appendChild(p);
  }

  function closeLicence() {
    if (lic && lic.locked) return;
    var o = document.getElementById('pmLicOverlay');
    if (o) o.remove();
  }

  function openLicence() {
    if (!lic) return;
    licCss();
    var old = document.getElementById('pmLicOverlay'); if (old) old.remove();
    var o = el('div', { id: 'pmLicOverlay', class: lic.locked ? 'locked' : '', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'pmLicTitle' });
    var p = el('div', { id: 'pmLicPanel' });
    o.appendChild(p);
    o.addEventListener('mousedown', function (e) { if (e.target === o) closeLicence(); });
    // Keep the tool from treating typing here as an edit (it records an Undo step on focus).
    ['focusin', 'input', 'change', 'keydown', 'keyup', 'click', 'paste'].forEach(function (t) {
      o.addEventListener(t, function (e) { e.stopPropagation(); });
    });

    if (lic.state === 'licensed') {
      p.appendChild(el('h2', { id: 'pmLicTitle' }, 'Program Mapping licence'));
      p.appendChild(el('p', null, 'This copy is licensed. Thank you.'));
      var dl = el('dl');
      [['Licensed to', lic.name || '-'], ['Email', lic.email], ['Serial', String(lic.serial)], ['Issued', lic.issued || '-'],
        ['Licence ends', lic.expires ? lic.expires + ' (' + plural(Math.max(0, lic.daysLeft), 'day') + ' left)' : 'Never']].forEach(function (r) {
        dl.appendChild(el('dt', null, r[0])); dl.appendChild(el('dd', null, r[1]));
      });
      p.appendChild(dl);
      var row = el('div', { class: 'pm-row' });
      var close = el('button', { type: 'button' }, 'Close');
      close.addEventListener('click', closeLicence);
      var rm = el('button', { type: 'button', class: 'pm-danger' }, 'Remove licence from this computer');
      rm.addEventListener('click', async function () {
        if (!confirm('Remove the product key from this computer?\n\nUse this before you move the licence to another computer. Keep your product key email so you can enter the key again.')) return;
        lic = await invoke('license_remove');
        drawBadge();
        if (lic.locked) location.reload(); else openLicence();
      });
      row.appendChild(close); row.appendChild(rm); p.appendChild(row);
    } else {
      var titles = { trial: 'Enter your product key', trialEnded: 'Your free trial has ended', licenceExpired: 'Your licence has ended',
        clock: 'Check your computer’s date', damaged: 'Enter your product key' };
      p.appendChild(el('h2', { id: 'pmLicTitle' }, titles[lic.state] || 'Enter your product key'));
      if (lic.state === 'trial') {
        p.appendChild(el('p', null, 'You are using the free trial. ' + (lic.daysLeft <= 1 ? 'Today is the last day.' : plural(lic.daysLeft, 'day') + ' left, ending ' + lic.trialEnds + '.') +
          ' Enter a product key to keep using Program Mapping after the trial.'));
      } else {
        p.appendChild(el('p', null, lic.message));
        p.appendChild(el('p', { class: 'pm-hint' }, 'Your saved workfiles are safe. Enter a product key to open them again.'));
      }
      if (lic.state === 'trial' && lic.message) p.appendChild(el('div', { class: 'pm-msg info' }, lic.message));
      buyLine(p);
      var f = el('form', { autocomplete: 'off' });
      f.appendChild(el('label', { for: 'pmLicName' }, 'Your name'));
      var name = el('input', { id: 'pmLicName', type: 'text' }); f.appendChild(name);
      f.appendChild(el('label', { for: 'pmLicEmail' }, 'Email the key was sent to'));
      var email = el('input', { id: 'pmLicEmail', type: 'email', required: '' }); f.appendChild(email);
      f.appendChild(el('label', { for: 'pmLicKey' }, 'Product key'));
      var key = el('textarea', { id: 'pmLicKey', rows: '4', placeholder: 'PM1-XXXXXX-XXXXXX-...', spellcheck: 'false', required: '' }); f.appendChild(key);
      f.appendChild(el('p', { class: 'pm-hint' }, 'Paste the whole key from your email. Dashes, spaces and line breaks are fine.'));
      var msg = el('div', { class: 'pm-msg err', role: 'alert' }); msg.hidden = true; f.appendChild(msg);
      var row2 = el('div', { class: 'pm-row' });
      var go = el('button', { type: 'submit' }, 'Activate');
      row2.appendChild(go);
      if (!lic.locked) {
        var later = el('button', { type: 'button', class: 'pm-ghost' }, 'Continue trial');
        later.addEventListener('click', closeLicence); row2.appendChild(later);
      } else {
        var quit = el('button', { type: 'button', class: 'pm-ghost' }, 'Close Program Mapping');
        quit.addEventListener('click', function () { invoke('close_app').catch(function () { }); }); row2.appendChild(quit);
      }
      f.appendChild(row2);
      f.addEventListener('submit', async function (e) {
        e.preventDefault();
        msg.hidden = true; go.disabled = true; go.textContent = 'Checking…';
        var wasLocked = lic.locked;
        try {
          lic = await invoke('license_activate', { name: name.value, email: email.value, key: key.value });
          drawBadge();
          if (wasLocked) { location.reload(); return; }
          var o2 = document.getElementById('pmLicOverlay'); if (o2) o2.remove();
          toast('Program Mapping is now licensed to ' + (lic.name || lic.email) + '. Thank you.');
        } catch (err) {
          msg.textContent = String(err && err.message ? err.message : err); msg.hidden = false;
          go.disabled = false; go.textContent = 'Activate';
        }
      });
      p.appendChild(f);
      setTimeout(function () { name.focus(); }, 0);
    }
    document.body.appendChild(o);
  }
  window.__pmLicence = openLicence;

  async function startLicence() {
    try { lic = await invoke('license_status'); } catch (e) { console.warn('Licence status unavailable.', e); return; }
    drawBadge();
    if (lic.locked) openLicence();
    document.addEventListener('keydown', function (e) {
      if (e.ctrlKey && e.shiftKey && (e.key === 'L' || e.key === 'l')) { e.preventDefault(); openLicence(); }
      else if (e.key === 'Escape' && document.getElementById('pmLicOverlay')) closeLicence();
    }, true);
  }

  /* ---------- start-up ---------- */
  function install() {
    licCss();
    startLicence();
    var hint = document.querySelector('.file-location-panel > .hint');
    if (hint) {
      hint.textContent = 'In the desktop app, Select / change folder opens the Windows folder dialog. The app remembers each folder you choose and can only read and write inside the folders and files you pick. Every Save dialog opens in the manual Save workfile folder, and you can still change the folder or file name there.';
    }
    if (T.event && typeof T.event.listen === 'function') {
      T.event.listen('pm://close-requested', handleClose).then(function () { return invoke('bridge_ready'); })
        .catch(function (e) { console.warn('Close handler not installed.', e); });
    }
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', install);
  else install();
})();
