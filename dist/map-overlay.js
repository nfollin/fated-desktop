const MAP_WIDTH = 1200;
const MAP_HEIGHT = 1100;
const VIEWPORT_PX = 224;
const MAP_NS = 'http://www.w3.org/2000/svg';
const CARDINALS = ['N', 'NE', 'E', 'SE', 'S', 'SW', 'W', 'NW'];

const idleEl = document.getElementById('map-idle');
const cardEl = document.getElementById('map-card');
const locEl = document.getElementById('map-loc');
const metaEl = document.getElementById('map-meta');
const svgEl = document.getElementById('map-svg');
const trailLayer = document.getElementById('map-trail');
const landmarksLayer = document.getElementById('map-landmarks');
const selfLayer = document.getElementById('map-self');

let landmarks = [];
let mapZoom = 3.5;
let zoomInKey = 'Equal';
let zoomOutKey = 'Minus';
let mapTrail = true;
let currentState = { status: 'unavailable' };
let trailSpecies = null;
let trailPoints = [];

function svgNode(tag, attrs = {}) {
  const node = document.createElementNS(MAP_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    node.setAttribute(k, String(v));
  }
  return node;
}

function projectPoint(lat, lon) {
  return {
    x: MAP_WIDTH / 2 + lon / 1000,
    y: MAP_HEIGHT / 2 + lat / 1000,
  };
}

function formatKeyShort(key) {
  if (!key || typeof key !== 'string') return '';
  const tail = key.split('+').pop();
  const map = {
    Equal: '=',
    Minus: '-',
    NumpadAdd: 'N+',
    NumpadSubtract: 'N-',
    BracketLeft: '[',
    BracketRight: ']',
    Backquote: '`',
    Space: 'Spc',
  };
  const prefix = key.includes('+') ? key.split('+').slice(0, -1).map(m => m[0]).join('+') + '+' : '';
  return prefix + (map[tail] || tail);
}

function cardinalFromYaw(yawDeg) {
  if (typeof yawDeg !== 'number' || !Number.isFinite(yawDeg)) return '';
  const bearing = (((yawDeg + 90) % 360) + 360) % 360;
  return CARDINALS[Math.round(bearing / 45) % 8];
}

function nearestLandmark(pt) {
  let best = null;
  let bestDist = Infinity;
  for (const lm of landmarks) {
    const d = Math.hypot(lm.x - pt.x, lm.y - pt.y);
    if (d < bestDist) {
      bestDist = d;
      best = lm;
    }
  }
  return best;
}

function renderLandmarks(pt, span, scale) {
  if (!landmarksLayer) return;
  landmarksLayer.replaceChildren();
  const half = span * 0.65;
  for (const lm of landmarks) {
    if (Math.abs(lm.x - pt.x) > half || Math.abs(lm.y - pt.y) > half) continue;
    const g = svgNode('g', { transform: `translate(${lm.x.toFixed(2)} ${lm.y.toFixed(2)})` });
    const inner = svgNode('g', { transform: `scale(${scale.toFixed(4)})` });
    let shape;
    if (lm.category === 'water') {
      shape = svgNode('circle', { r: 4, class: 'landmark-shape water' });
    } else if (lm.category === 'structure') {
      shape = svgNode('rect', { x: -3.5, y: -3.5, width: 7, height: 7, class: 'landmark-shape structure' });
    } else {
      shape = svgNode('path', { d: 'M 0 -5 L 5 0 L 0 5 L -5 0 Z', class: 'landmark-shape' });
    }
    const label = svgNode('text', { x: 0, y: -8, class: 'landmark-label' });
    label.textContent = lm.name;
    inner.append(shape, label);
    g.append(inner);
    landmarksLayer.append(g);
  }
}

function renderTrail() {
  if (!trailLayer) return;
  trailLayer.replaceChildren();
  if (!mapTrail || trailPoints.length < 2) return;
  const line = svgNode('polyline', {
    points: trailPoints.map(p => `${p.x.toFixed(2)},${p.y.toFixed(2)}`).join(' '),
    fill: 'none',
    stroke: '#f29d4b',
    'stroke-width': '2',
    'stroke-linecap': 'round',
    'stroke-linejoin': 'round',
    'stroke-dasharray': '4 3',
    'vector-effect': 'non-scaling-stroke',
  });
  trailLayer.append(line);
}

function renderSelf(pt, headingDeg, actorHeadingDeg, scale) {
  if (!selfLayer) return;
  selfLayer.replaceChildren();
  const g = svgNode('g', { transform: `translate(${pt.x.toFixed(2)} ${pt.y.toFixed(2)})` });
  const inner = svgNode('g', { transform: `scale(${scale.toFixed(4)})` });

  if (typeof headingDeg === 'number' && Number.isFinite(headingDeg)) {
    const coneGroup = svgNode('g', { transform: `rotate(${headingDeg.toFixed(1)})` });
    coneGroup.append(svgNode('path', {
      d: 'M 0 0 L 32 -14 A 34 34 0 0 1 32 14 Z',
      class: 'self-cone',
    }));
    inner.append(coneGroup);
  }

  const arrowDeg = typeof actorHeadingDeg === 'number' && Number.isFinite(actorHeadingDeg)
    ? actorHeadingDeg
    : headingDeg;
  if (typeof arrowDeg === 'number' && Number.isFinite(arrowDeg)) {
    const arrowGroup = svgNode('g', { transform: `rotate(${arrowDeg.toFixed(1)})` });
    arrowGroup.append(svgNode('path', {
      d: 'M 9 -5.5 L 21 0 L 9 5.5 L 12 0 Z',
      class: 'self-arrow',
    }));
    inner.append(arrowGroup);
  }

  inner.append(
    svgNode('circle', { r: 6.5, class: 'self-halo' }),
    svgNode('circle', { r: 4.2, class: 'self-core' }),
  );
  g.append(inner);
  selfLayer.append(g);
}

function renderMap() {
  const s = currentState;
  const active = s && s.status === 'in_game' && Number.isFinite(s.lat) && Number.isFinite(s.lon);
  if (idleEl) idleEl.hidden = Boolean(active);
  if (cardEl) cardEl.hidden = !active;
  if (!active || !svgEl) return;

  const pt = projectPoint(s.lat, s.lon);
  const clampedZoom = Math.max(1.5, Math.min(12, Number(mapZoom) || 3.5));
  const span = MAP_WIDTH / clampedZoom;
  const scale = span / VIEWPORT_PX;
  const vx = pt.x - span / 2;
  const vy = pt.y - span / 2;
  svgEl.setAttribute('viewBox', `${vx.toFixed(2)} ${vy.toFixed(2)} ${span.toFixed(2)} ${span.toFixed(2)}`);

  const headingDeg = typeof s.headingDeg === 'number' && Number.isFinite(s.headingDeg) ? s.headingDeg : null;
  const actorHeadingDeg = typeof s.actorHeadingDeg === 'number' && Number.isFinite(s.actorHeadingDeg) ? s.actorHeadingDeg : null;
  const dirLabel = cardinalFromYaw(headingDeg ?? actorHeadingDeg);
  const near = nearestLandmark(pt);
  if (locEl) {
    const baseName = near ? near.name : (s.species || 'Gateway');
    locEl.textContent = dirLabel ? `${baseName} · ${dirLabel}` : baseName;
  }
  if (metaEl) {
    const zoomStr = `${clampedZoom.toFixed(2).replace(/\.?0+$/, '')}×`;
    metaEl.textContent = `${zoomStr} [${formatKeyShort(zoomOutKey)} / ${formatKeyShort(zoomInKey)}]`;
  }

  renderTrail();
  renderLandmarks(pt, span, scale);
  renderSelf(pt, headingDeg, actorHeadingDeg, scale);
}

function applyMapState(next) {
  if (!next || next.status !== 'in_game' || !Number.isFinite(next.lat) || !Number.isFinite(next.lon)) {
    currentState = { status: 'unavailable' };
    trailSpecies = null;
    trailPoints = [];
    renderMap();
    return;
  }
  currentState = next;
  const pt = projectPoint(next.lat, next.lon);
  if (next.species && trailSpecies && next.species !== trailSpecies) {
    trailPoints = [];
  }
  if (next.species) trailSpecies = next.species;
  const prev = trailPoints[trailPoints.length - 1];
  const dist = prev ? Math.hypot(pt.x - prev.x, pt.y - prev.y) : Infinity;
  if (dist >= 1.2) {
    trailPoints.push({ x: pt.x, y: pt.y });
    if (trailPoints.length > 60) trailPoints = trailPoints.slice(-60);
  }
  renderMap();
}

function applyMapConfig(cfg) {
  if (!cfg || typeof cfg !== 'object') return;
  if (typeof cfg.mapZoom === 'number' && Number.isFinite(cfg.mapZoom)) {
    mapZoom = cfg.mapZoom;
  }
  if (typeof cfg.zoomInKey === 'string' && cfg.zoomInKey) {
    zoomInKey = cfg.zoomInKey;
  }
  if (typeof cfg.zoomOutKey === 'string' && cfg.zoomOutKey) {
    zoomOutKey = cfg.zoomOutKey;
  }
  if (typeof cfg.mapTrail === 'boolean') {
    mapTrail = cfg.mapTrail;
  }
  renderMap();
}

async function loadLandmarks() {
  try {
    const resp = await fetch('gateway-data.json');
    if (!resp.ok) return;
    const data = await resp.json();
    if (!Array.isArray(data?.landmarks)) return;
    landmarks = data.landmarks
      .filter(lm => lm && typeof lm.name === 'string' && Number.isFinite(lm.lat) && Number.isFinite(lm.lon))
      .map(lm => {
        const pt = projectPoint(lm.lat, lm.lon);
        return { name: lm.name, category: lm.category || 'region', x: pt.x, y: pt.y };
      });
    renderMap();
  } catch {
    // Optional landmark labels fail cleanly if asset unavailable.
  }
}

void loadLandmarks();

if (window.__TAURI__?.event?.listen) {
  window.__TAURI__.event.listen('map-overlay-state', ev => applyMapState(ev?.payload));
  window.__TAURI__.event.listen('map-overlay-config', ev => applyMapConfig(ev?.payload));
}
