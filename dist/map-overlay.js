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
const groupLayer = document.getElementById('map-group-members');
const reducedMotionQuery = typeof window !== 'undefined' ? window.matchMedia?.('(prefers-reduced-motion: reduce)') : null;

let landmarks = [];
let mapZoom = 3.5;
let zoomInKey = 'Equal';
let zoomOutKey = 'Minus';
let mapTrail = true;
let currentState = { status: 'unavailable' };
let trailSpecies = null;
let trailPoints = [];
let groupExpiryTimer;

// Persistent self-marker nodes updated via transform attributes (no DOM thrash).
let selfNodes = null;
let animFrame = 0;
let lastFrameAt = 0;
let hasDisplayedPose = false;
let dispX = MAP_WIDTH / 2;
let dispY = MAP_HEIGHT / 2;
let dispZoom = 3.5;
let dispHeading = null;
let dispActorHeading = null;
let targetX = MAP_WIDTH / 2;
let targetY = MAP_HEIGHT / 2;
let targetZoom = 3.5;
let targetHeading = null;
let targetActorHeading = null;
let lastLandmarkCenterX = -Infinity;
let lastLandmarkCenterY = -Infinity;
let lastLandmarkSpan = -1;

if (idleEl) idleEl.hidden = true;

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

function shortestAngleDelta(fromDeg, toDeg) {
  return ((((toDeg - fromDeg) % 360) + 540) % 360) - 180;
}

function normalizeDeg(deg) {
  return ((deg % 360) + 360) % 360;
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

// Static paths stay in world space while the viewport follows the player.
const geography = document.getElementById('map-geography');
const defaults = { sanctuaries: true, migrationZones: true, bridges: true, structures: true };
let layers = defaults;
const details = [];

function updateLayers(next = defaults) {
  const changed = Object.keys({ ...layers, ...next }).some(key => next[key] !== layers[key]);
  layers = next;
  if (!changed) return;
  for (const group of geography.children) {
    group.style.display = layers[group.dataset.layer] ? '' : 'none';
  }
  lastLandmarkSpan = -1;
}

function addLayer(key) {
  const group = svgNode('g', { 'data-layer': key });
  group.style.display = layers[key] ? '' : 'none';
  geography.append(group);
  return group;
}

function addZones(data) {
  for (const [key, color, dash] of [
    ['sanctuaries', '#ef913d', 'none'],
    ['migrationZones', '#ad8adc', '5 3'],
    ['patrolZones', '#f5e642', '1.8 2'],
  ]) {
    const group = addLayer(key);
    for (const { lat, lon, radius, vertices } of data[key] ?? []) {
      const style = {
        fill: color, 'fill-opacity': 0.075, stroke: color, 'stroke-dasharray': dash,
        'vector-effect': 'non-scaling-stroke',
      };
      if (vertices) {
        const points = vertices.map(([x, y]) => {
          const point = projectPoint(y, x);
          return point.x + ',' + point.y;
        });
        group.append(svgNode('polygon', { ...style, points: points.join(' ') }));
      } else {
        const { x, y } = projectPoint(lat, lon);
        group.append(svgNode('circle', { ...style, cx: x, cy: y, r: radius / 1000 }));
      }
    }
  }
}

function addRoutes(ref) {
  for (const [key, paths, color, width, dash] of [
    ['roads', ref.roads, '#f2e2b8', 1, 'none'],
    ['structures', ref.walls, '#bc7855', 1.4, 'none'],
    ['bridges', ref.tunnels, '#ead2a9', 1.5, '3 2'],
    ['bridges', ref.bridges, '#ffe1a2', 2.4, 'none'],
  ]) {
    const group = addLayer(key);
    const d = paths.map(path => 'M' + path.map(([lon, lat]) => {
      const { x, y } = projectPoint(lat, lon);
      return x + ',' + y;
    }).join(' ')).join('');
    const attrs = { d, fill: 'none', 'stroke-linecap': 'round', 'stroke-linejoin': 'round',
      'stroke-dasharray': dash, 'vector-effect': 'non-scaling-stroke' };
    group.append(
      svgNode('path', { ...attrs, stroke: '#211c19aa', 'stroke-width': width + 1.5 }),
      svgNode('path', { ...attrs, stroke: color, 'stroke-width': width }),
    );
  }
}

const foodSymbols = {
  fruits: ['#dc9e80', 'M0 3C-5 0 -3 -4 0 -2C3 -4 5 0 0 3ZM0 -2Q1 -5 3 -4L0 -2Z'],
  vegetables: ['#b6bd81', 'M0 -4L3 -1L2 3H-2L-3 -1Z'],
  mushrooms: ['#d9c18e', 'M-4 0C-3 -5 3 -5 4 0Z M-1 0H1V3H-1Z'],
};

async function loadDetails() {
  try {
    const response = await fetch('gateway-reference.json');
    if (!response.ok) return;
    const ref = await response.json();
    addRoutes(ref);
    for (const key of ['structures', 'placeNames', ...Object.keys(foodSymbols)]) {
      for (const p of ref[key === 'placeNames' ? 'areas' : key]) {
        const { x, y } = projectPoint(p.lat, p.lon);
        if (!foodSymbols[key] && landmarks.some(lm => lm.x === x && lm.y === y)) continue;
        details.push({ x, y, key, name: p.name, category: key === 'structures' ? 'structure' : 'region' });
      }
    }
    renderMap(true);
  } catch {
    // The self marker, trail and terrain work independently of optional layers.
  }
}

function renderLandmarks(pt, span, scale, force = false) {
  if (!landmarksLayer) return;
  if (
    !force &&
    Math.abs(pt.x - lastLandmarkCenterX) < 1.5 &&
    Math.abs(pt.y - lastLandmarkCenterY) < 1.5 &&
    Math.abs(span - lastLandmarkSpan) < 2.0
  ) {
    return;
  }
  lastLandmarkCenterX = pt.x;
  lastLandmarkCenterY = pt.y;
  lastLandmarkSpan = span;
  landmarksLayer.replaceChildren();
  const half = span * 0.55;
  const visible = [...landmarks, ...details].filter(lm =>
    (!lm.key || layers[lm.key]) && Math.abs(lm.x - pt.x) <= half && Math.abs(lm.y - pt.y) <= half
  );
  // Reserve every symbol before placing names, even those drawn later.
  const boxes = visible.map(lm => ({
    x: (lm.x - pt.x) / scale, y: (lm.y - pt.y) / scale, width: 5, height: 5,
  }));
  for (const lm of visible) {
    const g = svgNode('g', { transform: `translate(${lm.x.toFixed(2)} ${lm.y.toFixed(2)})` });
    const inner = svgNode('g', { transform: `scale(${scale.toFixed(4)})` });
    let shape;
    const food = foodSymbols[lm.key];
    if (food) {
      shape = svgNode('path', { fill: food[0], d: food[1], stroke: '#141210', 'stroke-width': 1 });
    } else if (lm.category === 'water') {
      shape = svgNode('circle', { r: 4, class: 'landmark-shape water' });
    } else if (lm.category === 'structure') {
      shape = svgNode('rect', { x: -3.5, y: -3.5, width: 7, height: 7, class: 'landmark-shape structure' });
    } else {
      shape = svgNode('path', { d: 'M 0 -5 L 5 0 L 0 5 L -5 0 Z', class: 'landmark-shape' });
    }
    inner.append(shape);
    // Prefer the main landmarks and leave room around the heading and compass.
    const x = (lm.x - pt.x) / scale;
    const y = (lm.y - pt.y) / scale - 12;
    const width = lm.name.length * 3.2 + 3;
    if (!food && Math.abs(x) + width < VIEWPORT_PX / 2 && Math.abs(y) < VIEWPORT_PX / 2 - 8 &&
        !(x - width < -85 && y < -85) && !(Math.abs(x) < width + 20 && Math.abs(y) < 21) &&
        !boxes.some(b => Math.abs(b.x - x) < width + b.width && Math.abs(b.y - y) < b.height + 7)) {
      const label = svgNode('text', { x: 0, y: -8, class: 'landmark-label' });
      label.textContent = lm.name;
      inner.append(label);
      boxes.push({ x, y, width, height: 7 });
    }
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

function ensureSelfNodes() {
  if (selfNodes || !selfLayer) return selfNodes;
  const root = svgNode('g');
  const inner = svgNode('g');
  const coneGroup = svgNode('g');
  coneGroup.append(svgNode('path', {
    d: 'M 0 0 L 32 -14 A 34 34 0 0 1 32 14 Z',
    class: 'self-cone',
  }));
  const arrowGroup = svgNode('g');
  arrowGroup.append(svgNode('path', {
    d: 'M 9 -5.5 L 21 0 L 9 5.5 L 12 0 Z',
    class: 'self-arrow',
  }));
  const halo = svgNode('circle', { r: 6.5, class: 'self-halo' });
  const core = svgNode('circle', { r: 4.2, class: 'self-core' });
  inner.append(coneGroup, arrowGroup, halo, core);
  root.append(inner);
  selfLayer.replaceChildren(root);
  selfNodes = { root, inner, coneGroup, arrowGroup };
  return selfNodes;
}

function renderSelf(x, y, headingDeg, actorHeadingDeg, scale) {
  const nodes = ensureSelfNodes();
  if (!nodes) return;
  nodes.root.setAttribute('transform', `translate(${x.toFixed(2)} ${y.toFixed(2)})`);
  nodes.inner.setAttribute('transform', `scale(${scale.toFixed(4)})`);

  if (typeof headingDeg === 'number' && Number.isFinite(headingDeg)) {
    nodes.coneGroup.style.display = '';
    nodes.coneGroup.setAttribute('transform', `rotate(${headingDeg.toFixed(1)})`);
  } else {
    nodes.coneGroup.style.display = 'none';
  }

  const arrowDeg = typeof actorHeadingDeg === 'number' && Number.isFinite(actorHeadingDeg)
    ? actorHeadingDeg
    : headingDeg;
  if (typeof arrowDeg === 'number' && Number.isFinite(arrowDeg)) {
    nodes.arrowGroup.style.display = '';
    nodes.arrowGroup.setAttribute('transform', `rotate(${arrowDeg.toFixed(1)})`);
  } else {
    nodes.arrowGroup.style.display = 'none';
  }
}

function clearGroupMarkers() {
  clearTimeout(groupExpiryTimer);
  delete currentState.group;
  groupLayer.replaceChildren();
}

function renderGroupMarkers(scale) {
  const group = currentState.group;
  if (!group || group.expiresAtMs <= Date.now()) {
    if (group) clearGroupMarkers();
    return;
  }

  const half = VIEWPORT_PX / 2;
  const edge = half - 10;
  const occupied = [{ x: 0, y: 0 }];
  const markers = [];
  for (const member of group.members) {
    const x = (member.x - dispX) / scale;
    const y = (member.y - dispY) / scale;
    if (Math.abs(x) > half || Math.abs(y) > half) continue;

    // Keep numbered badges legible when players share the same map cell.
    for (let i = 0; i < 80; i++) {
      const radius = 21 * Math.ceil(Math.sqrt(i / 6));
      const u = Math.max(-edge, Math.min(edge, x + radius * Math.cos(i * 2.4)));
      const v = Math.max(-edge, Math.min(edge, y + radius * Math.sin(i * 2.4)));
      if (u < -75 && v < -83) continue; // North indicator.
      if (occupied.some(point => Math.hypot(point.x - u, point.y - v) < 19)) continue;
      occupied.push({ x: u, y: v });

      const marker = svgNode('g', {
        class: 'group-marker',
        transform: `translate(${member.x} ${member.y}) scale(${scale})`,
      });
      const dx = u - x;
      const dy = v - y;
      if (Math.hypot(dx, dy) > 1) marker.append(svgNode('line', { x2: dx, y2: dy }));
      const badge = svgNode('g', { transform: `translate(${dx} ${dy})` });
      const label = svgNode('text', { y: 3.5 });
      label.textContent = member.number;
      badge.append(svgNode('circle', { r: 8.5 }), label);
      marker.append(badge);
      markers.push(marker);
      break;
    }
  }
  groupLayer.replaceChildren(...markers);
}

function drawFrame(forceLandmarks = false) {
  if (!svgEl) return;
  const clampedZoom = Math.max(1.5, Math.min(12, dispZoom));
  const span = MAP_WIDTH / clampedZoom;
  const scale = span / VIEWPORT_PX;
  const vx = dispX - span / 2;
  const vy = dispY - span / 2;
  svgEl.setAttribute('viewBox', `${vx.toFixed(2)} ${vy.toFixed(2)} ${span.toFixed(2)} ${span.toFixed(2)}`);
  renderLandmarks({ x: dispX, y: dispY }, span, scale, forceLandmarks);
  renderSelf(dispX, dispY, dispHeading, dispActorHeading, scale);
  renderGroupMarkers(scale);
}

function stopAnimLoop() {
  if (animFrame) {
    cancelAnimationFrame(animFrame);
    animFrame = 0;
  }
}

function snapToTarget() {
  dispX = targetX;
  dispY = targetY;
  dispZoom = targetZoom;
  dispHeading = targetHeading;
  dispActorHeading = targetActorHeading;
  hasDisplayedPose = true;
}

function hasConverged() {
  const posDone = Math.abs(targetX - dispX) < 0.05 && Math.abs(targetY - dispY) < 0.05;
  const zoomDone = Math.abs(targetZoom - dispZoom) < 0.005;
  const headDone = targetHeading === null || dispHeading === null || Math.abs(shortestAngleDelta(dispHeading, targetHeading)) < 0.2;
  const actorDone = targetActorHeading === null || dispActorHeading === null || Math.abs(shortestAngleDelta(dispActorHeading, targetActorHeading)) < 0.2;
  return posDone && zoomDone && headDone && actorDone;
}

function stepAnimation(now) {
  animFrame = 0;
  const s = currentState;
  const active = s && s.status === 'in_game' && Number.isFinite(s.lat) && Number.isFinite(s.lon);
  if (!active) return;

  const dt = Math.min(0.1, Math.max(0.001, (now - lastFrameAt) / 1000));
  lastFrameAt = now;
  const alpha = 1 - Math.exp(-14 * dt);

  dispX += (targetX - dispX) * alpha;
  dispY += (targetY - dispY) * alpha;
  dispZoom += (targetZoom - dispZoom) * alpha;
  if (targetHeading === null) {
    dispHeading = null;
  } else if (dispHeading === null) {
    dispHeading = targetHeading;
  } else {
    dispHeading = normalizeDeg(dispHeading + shortestAngleDelta(dispHeading, targetHeading) * alpha);
  }
  if (targetActorHeading === null) {
    dispActorHeading = null;
  } else if (dispActorHeading === null) {
    dispActorHeading = targetActorHeading;
  } else {
    dispActorHeading = normalizeDeg(dispActorHeading + shortestAngleDelta(dispActorHeading, targetActorHeading) * alpha);
  }

  if (hasConverged()) {
    snapToTarget();
    drawFrame(false);
    return;
  }

  drawFrame(false);
  animFrame = requestAnimationFrame(stepAnimation);
}

function scheduleAnimation() {
  if (reducedMotionQuery?.matches || !hasDisplayedPose) {
    stopAnimLoop();
    snapToTarget();
    drawFrame(false);
    return;
  }
  if (hasConverged()) {
    stopAnimLoop();
    snapToTarget();
    drawFrame(false);
    return;
  }
  if (!animFrame) {
    lastFrameAt = performance.now();
    animFrame = requestAnimationFrame(stepAnimation);
  }
}

function renderMap(forceLandmarks = false) {
  const s = currentState;
  const active = s && s.status === 'in_game' && Number.isFinite(s.lat) && Number.isFinite(s.lon);
  // Never flash "MAP · NOT IN GAME" clutter when unspawned or cloaked.
  if (idleEl) idleEl.hidden = true;
  if (cardEl) cardEl.hidden = !active;
  if (!active || !svgEl) {
    stopAnimLoop();
    hasDisplayedPose = false;
    return;
  }

  const pt = projectPoint(s.lat, s.lon);
  targetX = pt.x;
  targetY = pt.y;
  targetZoom = Math.max(1.5, Math.min(12, Number(mapZoom) || 3.5));
  targetHeading = typeof s.headingDeg === 'number' && Number.isFinite(s.headingDeg) ? s.headingDeg : null;
  targetActorHeading = typeof s.actorHeadingDeg === 'number' && Number.isFinite(s.actorHeadingDeg) ? s.actorHeadingDeg : null;

  const dirLabel = cardinalFromYaw(targetHeading ?? targetActorHeading);
  const near = nearestLandmark(pt);
  if (locEl) {
    const baseName = near ? near.name : (s.species || 'Gateway');
    locEl.textContent = dirLabel ? `${baseName} · ${dirLabel}` : baseName;
  }
  if (metaEl) {
    const zoomStr = `${targetZoom.toFixed(2).replace(/\.?0+$/, '')}×`;
    metaEl.textContent = `${zoomStr} [${formatKeyShort(zoomOutKey)} / ${formatKeyShort(zoomInKey)}]`;
  }

  renderTrail();
  if (!hasDisplayedPose || forceLandmarks || reducedMotionQuery?.matches) {
    stopAnimLoop();
    snapToTarget();
    drawFrame(forceLandmarks);
    return;
  }
  scheduleAnimation();
}

function applyMapState(next) {
  clearGroupMarkers();
  if (!next || next.status !== 'in_game' || !Number.isFinite(next.lat) || !Number.isFinite(next.lon)) {
    currentState = { status: 'unavailable' };
    trailSpecies = null;
    trailPoints = [];
    renderMap();
    return;
  }
  currentState = next;
  if (next.group) {
    const ttl = next.group.expiresAtMs - Date.now();
    if (ttl > 0 && ttl <= 5000) groupExpiryTimer = setTimeout(clearGroupMarkers, ttl);
    else clearGroupMarkers();
  }
  updateLayers(next.layers);
  const pt = projectPoint(next.lat, next.lon);
  if (next.species && trailSpecies && next.species !== trailSpecies) {
    trailPoints = [];
    hasDisplayedPose = false;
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
    addZones(data);
    landmarks = data.landmarks
      .filter(lm => lm && typeof lm.name === 'string' && Number.isFinite(lm.lat) && Number.isFinite(lm.lon))
      .map(lm => {
        const pt = projectPoint(lm.lat, lm.lon);
        return { name: lm.name, category: lm.category || 'region', x: pt.x, y: pt.y };
      });
    renderMap(true);
  } catch {
    // Optional landmark labels fail cleanly if asset unavailable.
  }
}

void loadLandmarks().then(loadDetails);

if (window.__TAURI__?.event?.listen) {
  window.__TAURI__.event.listen('map-overlay-state', ev => applyMapState(ev?.payload));
  window.__TAURI__.event.listen('map-overlay-config', ev => applyMapConfig(ev?.payload));
}
