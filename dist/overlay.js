const hud = document.getElementById('hud');
const label = document.getElementById('label');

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
}
