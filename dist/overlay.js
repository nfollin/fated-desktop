const wrap = document.getElementById('wrap');
const hud = document.getElementById('hud');
const label = document.getElementById('label');
const updateBadge = document.getElementById('update-badge');
const noticeEl = document.getElementById('notice');
const noticeTextEl = document.getElementById('notice-text') || noticeEl;
const noticeProgressEl = document.getElementById('notice-progress');
let noticeClearTimer = null;
let noticeTickTimer = null;
let noticeRafId = 0;
let noticesEnabled = true;

function applyState(s) {
  const connected = Boolean(s && s.connected);
  const deafened = Boolean(s && s.deafened);
  const muted = Boolean(s && s.muted);
  const talking = Boolean(connected && !muted && !deafened && s.speaking);
  hud.classList.toggle('connected', connected && !talking && !deafened && !muted);
  hud.classList.toggle('talking', talking);
  hud.classList.toggle('muted', connected && !deafened && muted);
  hud.classList.toggle('deafened', connected && deafened);
  label.textContent = !connected
    ? 'NOT CONNECTED'
    : deafened
      ? 'DEAFENED'
      : muted
        ? 'MUTED'
        : talking
          ? (s.whispering === true ? 'WHISPERING' : 'TALKING')
          : 'NOT TALKING';
}

function clearNotice() {
  if (noticeClearTimer) {
    clearTimeout(noticeClearTimer);
    noticeClearTimer = null;
  }
  if (noticeTickTimer) {
    clearInterval(noticeTickTimer);
    noticeTickTimer = null;
  }
  if (noticeRafId) {
    cancelAnimationFrame(noticeRafId);
    noticeRafId = 0;
  }
  if (!noticeEl) return;
  noticeEl.classList.remove('is-visible');
  noticeEl.hidden = true;
  if (noticeTextEl) noticeTextEl.textContent = '';
  if (noticeProgressEl) noticeProgressEl.style.transform = 'scaleX(0)';
  noticeEl.className = 'notice';
}

function applyNotice(n) {
  if (!noticeEl) return;
  clearNotice();
  if (!noticesEnabled || !n || n.kind === 'clear' || !n.text) return;
  noticeEl.className = `notice ${n.kind || 'info'}`;
  noticeEl.hidden = false;

  const ttl = Number.isFinite(n.expires_in_ms)
    ? Math.max(0, Math.min(65000, n.expires_in_ms))
    : 15000;
  const startedAt = performance.now();
  const deadlineMs = startedAt + ttl;

  const countdownMatch = typeof n.text === 'string'
    ? n.text.match(/^(.*?\()(\d+)s(\).*)$/)
    : null;
  if (countdownMatch && ttl > 1000) {
    const [, prefix, , suffix] = countdownMatch;
    const renderTick = () => {
      const secs = Math.max(0, Math.ceil((deadlineMs - performance.now()) / 1000));
      if (noticeTextEl) noticeTextEl.textContent = `${prefix}${secs}s${suffix}`;
      if (secs === 0 && noticeTickTimer) {
        clearInterval(noticeTickTimer);
        noticeTickTimer = null;
      }
    };
    renderTick();
    noticeTickTimer = setInterval(renderTick, 250);
  } else if (noticeTextEl) {
    noticeTextEl.textContent = n.text;
  }

  if (noticeProgressEl) {
    if (ttl > 0) {
      noticeProgressEl.style.transition = 'none';
      noticeProgressEl.style.transform = 'scaleX(1)';
      noticeRafId = requestAnimationFrame(() => {
        noticeEl.classList.add('is-visible');
        noticeProgressEl.style.transition = `transform ${ttl}ms linear`;
        noticeProgressEl.style.transform = 'scaleX(0)';
        noticeRafId = 0;
      });
    } else {
      noticeProgressEl.style.transform = 'scaleX(0)';
      noticeRafId = requestAnimationFrame(() => {
        noticeEl.classList.add('is-visible');
        noticeRafId = 0;
      });
    }
  } else {
    noticeEl.classList.add('is-visible');
  }

  if (ttl > 0) {
    noticeClearTimer = setTimeout(clearNotice, ttl);
  }
}

function applyConfig(cfg) {
  if (!cfg || typeof cfg !== 'object') return;
  const voiceStatus = cfg.voiceStatus !== false;
  noticesEnabled = cfg.notices !== false;
  if (hud) hud.hidden = !voiceStatus;
  if (!noticesEnabled) clearNotice();
  if (wrap && typeof cfg.align === 'string') {
    wrap.classList.toggle('align-right', cfg.align === 'right');
  }
}

function applyUpdate(u) {
  if (!updateBadge) return;
  const needs = Boolean(u && u.needsUpdate);
  updateBadge.hidden = !needs;
  if (needs) {
    const ver = typeof u.latestVersion === 'string' && u.latestVersion ? ` · v${u.latestVersion}` : '';
    updateBadge.textContent = `NEEDS UPDATE${ver}`;
  }
}

if (window.__TAURI__?.event?.listen) {
  window.__TAURI__.event.listen('voice-overlay-state', ev => applyState(ev?.payload));
  window.__TAURI__.event.listen('voice-overlay-notice', ev => applyNotice(ev?.payload));
  window.__TAURI__.event.listen('voice-overlay-align', ev => {
    if (wrap) wrap.classList.toggle('align-right', ev?.payload === 'right');
  });
  window.__TAURI__.event.listen('voice-overlay-config', ev => applyConfig(ev?.payload));
  window.__TAURI__.event.listen('voice-overlay-update', ev => applyUpdate(ev?.payload));
}
