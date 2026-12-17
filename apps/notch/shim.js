(() => {
  'use strict';
  if (window.__awrShellShimInstalled) return;
  if (window.location.origin !== 'https://awr-notch.local') return;
  if (!window.chrome || !window.chrome.webview) return;
  const webview = window.chrome.webview;
  if (typeof webview.postMessage !== 'function' || typeof webview.addEventListener !== 'function') return;
  window.__awrShellShimInstalled = true;

  const ORIGIN = 'https://awr-notch.local';
  const METHODS = new Set([
    'ping',
    'list_sessions',
    'get_receipt',
    'delete_session',
    'delete_all_local_history',
    'open_workspace',
    'export_resume_prompt',
    'export_receipt_markdown',
  ]);
  const MAX_LINE = 64 * 1024;
  const MAX_PENDING = 32;
  const MAX_BODY = 2 * 1024 * 1024;
  const TIMEOUT_MS = 10000;
  const origFetch = typeof window.fetch === 'function' ? window.fetch.bind(window) : null;
  const pending = new Map();
  let seq = 0;

  function isPlainObject(v) {
    return v !== null && typeof v === 'object' && !Array.isArray(v);
  }
  function jsonResponse(bodyText, status) {
    const s = Number.isInteger(status) && status >= 100 && status <= 599 ? status : 200;
    return new Response(bodyText, { status: s, headers: { 'content-type': 'application/json' } });
  }
  function errorResponse(status, code, message) {
    return jsonResponse(JSON.stringify({ ok: false, error: { code: code, message: message } }), status);
  }
  function urlOf(input) {
    try {
      if (typeof input === 'string') return input;
      if (input instanceof URL) return input.href;
      if (input && typeof input.url === 'string') return input.url;
      return '';
    } catch {
      return '';
    }
  }
  function pathAndOriginOf(url) {
    try {
      const u = new URL(url, window.location.href);
      return { origin: u.origin, pathname: u.pathname };
    } catch {
      return { origin: '', pathname: '' };
    }
  }
  function bodyText(input, init) {
    if (init && init.body != null) {
      if (typeof init.body !== 'string') return Promise.resolve(null);
      return Promise.resolve(init.body);
    }
    if (input && typeof input === 'object' && typeof input.clone === 'function') {
      try {
        return input.clone().text();
      } catch {
        return Promise.resolve(null);
      }
    }
    return Promise.resolve('');
  }

  webview.addEventListener('message', (ev) => {
    try {
      const data = typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data;
      if (!isPlainObject(data)) return;
      if (data.kind !== 'awr-ipc-response') return;
      if (typeof data.token !== 'string' || !/^shell-\d{1,20}$/.test(data.token)) return;
      const entry = pending.get(data.token);
      if (!entry) return;
      pending.delete(data.token);
      clearTimeout(entry.timer);
      let status = 200;
      if (Number.isInteger(data.status) && data.status >= 100 && data.status <= 599) {
        status = data.status;
      }
      let body;
      if (typeof data.body === 'string') {
        body = data.body;
      } else if (data.body == null) {
        body = '';
      } else {
        try {
          body = JSON.stringify(data.body);
        } catch {
          body = '';
        }
      }
      if (body.length > MAX_BODY) {
        entry.resolve(errorResponse(502, 'bridge_response_too_large', 'Bridge response is too large.'));
        return;
      }
      entry.resolve(jsonResponse(body, status));
    } catch {
      /* ignore malformed messages */
    }
  });

  window.fetch = function (input, init) {
    const url = urlOf(input);
    const method = String((init && init.method) || (input && input.method) || 'GET').toUpperCase();
    const target = pathAndOriginOf(url);
    if (target.origin !== ORIGIN) {
      if (origFetch) return origFetch(input, init);
      return Promise.reject(new TypeError('Fetch unavailable'));
    }
    if (target.pathname === '/api/health' && method === 'GET') {
      return Promise.resolve(jsonResponse(JSON.stringify({ bridge: true }), 200));
    }
    if (target.pathname !== '/api/ipc' || method !== 'POST') {
      if (origFetch) return origFetch(input, init);
      return Promise.resolve(errorResponse(404, 'not_found', 'Resource not available.'));
    }
    return bodyText(input, init).then(
      (text) =>
        new Promise((resolve, reject) => {
          if (typeof text !== 'string') {
            resolve(errorResponse(400, 'bad_request', 'Bridge request body must be a string.'));
            return;
          }
          let parsed;
          try {
            parsed = JSON.parse(text);
          } catch {
            resolve(errorResponse(400, 'bad_request', 'Bridge request body is not valid JSON.'));
            return;
          }
          if (!isPlainObject(parsed) || typeof parsed.method !== 'string' || !METHODS.has(parsed.method)) {
            resolve(errorResponse(400, 'bad_request', 'Bridge method is not allowed.'));
            return;
          }
          if ('params' in parsed && parsed.params !== undefined && !isPlainObject(parsed.params)) {
            resolve(errorResponse(400, 'bad_request', 'Bridge params must be an object.'));
            return;
          }
          if (pending.size >= MAX_PENDING) {
            resolve(errorResponse(429, 'bridge_busy', 'Too many pending bridge requests.'));
            return;
          }
          seq += 1;
          if (seq > 999999999) seq = 1;
          const token = 'shell-' + seq;
          const lineObj = { id: 'bridge-' + seq, method: parsed.method };
          if ('params' in parsed && parsed.params !== undefined) lineObj.params = parsed.params;
          let line;
          try {
            line = JSON.stringify(lineObj);
          } catch {
            resolve(errorResponse(400, 'bad_request', 'Bridge request is not serializable.'));
            return;
          }
          if (line.length > MAX_LINE || /[\r\n\0]/.test(line)) {
            resolve(
              errorResponse(400, 'bad_request', 'Bridge request is too large or contains control characters.'),
            );
            return;
          }
          const timer = setTimeout(() => {
            if (!pending.has(token)) return;
            pending.delete(token);
            reject(new Error('Bridge request timed out after 10s.'));
          }, TIMEOUT_MS);
          pending.set(token, { resolve, reject, timer });
          try {
            webview.postMessage({ kind: 'awr-ipc-request', token: token, line: line });
          } catch (e) {
            pending.delete(token);
            clearTimeout(timer);
            reject(e);
          }
        }),
    );
  };
})();
