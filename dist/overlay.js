const hud = document.getElementById('hud');
const label = document.getElementById('label');
const notice = document.getElementById('notice');
const NOTICE_KINDS = ['voice-required', 'storage-countdown', 'storage-voucher', 'info'];
let noticeTimer = null;

function clearNotice() {
  if (noticeTimer !== null) {
    clearTimeout(noticeTimer);
    noticeTimer = null;
  }
  if (!notice) return;
  notice.hidden = true;
  notice.textContent = '';
  for (const k of NOTICE_KINDS) {
    notice.classList.remove(k);
  }
}

function applyNotice(payload) {
  if (!notice || !payload) {
    clearNotice();
    return;
  }
  const kind = typeof payload.kind === 'string' ? payload.kind : '';
  const text = typeof payload.text === 'string' ? payload.text.trim() : '';
  if (kind === 'clear' || !text) {
    clearNotice();
    return;
  }
  if (noticeTimer !== null) {
    clearTimeout(noticeTimer);
    noticeTimer = null;
  }
  for (const k of NOTICE_KINDS) {
    notice.classList.toggle(k, k === kind);
  }
  notice.textContent = text;
  notice.hidden = false;

  const expiresInMs = typeof payload.expires_in_ms === 'number' && payload.expires_in_ms > 0
    ? payload.expires_in_ms
    : 0;
  if (expiresInMs > 0) {
    noticeTimer = setTimeout(clearNotice, expiresInMs);
  }
}

function applyState(s) {
  const connected = Boolean(s && s.connected);
  const deafened = Boolean(s && s.deafened);
  const muted = Boolean(s && s.muted);
  const talking = Boolean(connected && !muted && !deafened && s.speaking);
  hud.classList.toggle('connected', connected && !talking && !deafened);
  hud.classList.toggle('talking', talking);
  hud.classList.toggle('deafened', connected && deafened);
  label.textContent = !connected
    ? 'NOT CONNECTED'
    : deafened
      ? 'DEAFENED'
      : talking
        ? 'TALKING'
        : 'NOT TALKING';
}

if (window.__TAURI__?.event?.listen) {
  window.__TAURI__.event.listen('voice-overlay-state', ev => applyState(ev?.payload));
  window.__TAURI__.event.listen('voice-overlay-notice', ev => applyNotice(ev?.payload));
}
