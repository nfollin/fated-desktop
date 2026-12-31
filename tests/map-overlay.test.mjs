import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { chromium } from 'playwright-core';

test('Gateway HUD aligns terrain, public layers and the self marker', async t => {
  const browser = await chromium.launch({ channel: process.platform === 'win32' ? 'chrome' : undefined });
  t.after(() => browser.close());
  const page = await browser.newPage({ reducedMotion: 'reduce' });
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    assert.equal(url.origin, 'http://hud.local');
    return route.fulfill({ path: fileURLToPath(new URL('../dist' + url.pathname, import.meta.url)) });
  });
  await page.addInitScript(() => {
    window.listeners = {};
    window.__TAURI__ = { event: { listen: (name, fn) => { window.listeners[name] = fn; } } };
  });
  await page.goto('http://hud.local/map-overlay.html');
  const send = (payload, name = 'map-overlay-state') =>
    page.evaluate(([name, payload]) => window.listeners[name]({ payload }), [name, payload]);
  const card = page.locator('#map-card');
  assert.equal(await card.isVisible(), false);
  await page.locator('[data-layer="roads"]').waitFor({ state: 'attached' });

  const peak = { status: 'in_game', lat: -292000, lon: 276000, headingDeg: 0 };
  await send(peak);
  assert.equal(await page.locator('#map-loc').innerText(), 'Summit · E');
  const terrain = await page.locator('#map-svg image').evaluate(async node => {
    const image = new Image();
    image.src = node.href.baseVal;
    await image.decode();
    return [node.x, node.y, node.width, node.height].map(v => v.baseVal.value)
      .concat(image.naturalWidth, image.naturalHeight);
  });
  assert.deepEqual(terrain, [0, 0, 1200, 1100, 3600, 3300]);
  assert.equal(await page.locator('#map-self > g').getAttribute('transform'), 'translate(876.00 258.00)');
  const visible = key => page.locator('[data-layer="' + key + '"]').first().evaluate(
    node => getComputedStyle(node).display !== 'none'
  );
  const sanctuaries = page.locator('[data-layer="sanctuaries"]');
  assert.ok(await visible('sanctuaries'));
  assert.equal(await sanctuaries.locator('circle').count(), 1);
  assert.equal(Number(await sanctuaries.locator('circle').getAttribute('r')), 6.7733);
  const outlines = await sanctuaries.locator('polygon').evaluateAll(nodes =>
    nodes.map(node => ({ count: node.points.length, x: node.points[0].x, y: node.points[0].y })));
  assert.deepEqual(outlines.map(p => p.count).sort((a,b) => a-b), [4, 4, 64, 64, 64, 64]);
  assert.ok(outlines.some(p => Math.abs(p.x - 774.846) < 0.001 && Math.abs(p.y - 304.706) < 0.001));
  assert.ok(await visible('bridges'));
  assert.equal(await visible('roads'), false);
  const layers = { sanctuaries: false, roads: true, bridges: false, patrolZones: true };
  await send({ ...peak, layers });
  assert.equal(await visible('bridges'), false);
  assert.equal(await visible('sanctuaries'), false);
  assert.ok(await visible('roads'));
  assert.ok(await visible('patrolZones'));
  assert.equal(await page.locator('#map-trail polyline').count(), 0);

  const members = [{ number: 2, x: 875, y: 260 }, { number: 3, x: 875, y: 260 }];
  const group = { members, expiresAtMs: Date.now() + 5000 };
  const markers = page.locator('#map-group-members .group-marker');
  await send({ ...peak, group });
  assert.deepEqual(await markers.locator('text').allTextContents(), ['2', '3']);
  assert.match(await markers.first().getAttribute('transform'), /^translate\(875 260\)/);
  const badges = await markers.locator('circle').evaluateAll(circles => circles.map(circle => {
    const { x, y, width } = circle.getBoundingClientRect();
    return { x, y, width };
  }));
  assert.ok(Math.hypot(badges[0].x - badges[1].x, badges[0].y - badges[1].y) > badges[0].width);
  await send(peak);
  assert.equal(await markers.count(), 0, 'revocation clears the group while keeping the map active');
  assert.ok(await card.isVisible());
  await send({ ...peak, group: { members, expiresAtMs: Date.now() + 500 } });
  assert.equal(await markers.count(), 2);
  await markers.first().waitFor({ state: 'detached' });
  assert.ok(await card.isVisible());
  await send({ ...peak, group: { members, expiresAtMs: Date.now() - 1 } });
  assert.equal(await markers.count(), 0, 'replayed native state keeps its original expiration');

  await send({ mapZoom: 11 }, 'map-overlay-config');
  await send({ ...peak, lon: 362953, lat: -249441, layers: { ...layers, bridges: true } });
  // This measured vertex of the first span must fall under the player, even at high zoom.
  const onBridge = await page.locator('[data-layer="bridges"] path').last().evaluate(path => {
    const player = document.querySelector('.self-core').getBoundingClientRect();
    const center = new DOMPoint(player.x + player.width / 2, player.y + player.height / 2);
    return path.isPointInStroke(center.matrixTransform(path.getScreenCTM().inverse()));
  });
  assert.ok(onBridge);
  assert.equal(await page.locator('#map-trail polyline').count(), 1);
  await send({ ...peak, group: { members, expiresAtMs: Date.now() + 5000 } });
  assert.equal(await markers.count(), 2);
  await send({ status: 'unavailable' });
  assert.equal(await markers.count(), 0);
  assert.equal(await card.isVisible(), false);
  await send(peak);
  assert.equal(await page.locator('#map-trail polyline').count(), 0);
});

test('voice HUD distinguishes Whisper from normal speech and clears stale activity', async t => {
  const browser = await chromium.launch({ channel: process.platform === 'win32' ? 'chrome' : undefined });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 240, height: 60 } });
  await page.addInitScript(() => {
    window.__TAURI__ = { event: { listen(name, handler) {
      if (name === 'voice-overlay-state') window.showVoice = handler;
    } } };
  });
  await page.goto(new URL('../dist/overlay.html', import.meta.url).href);
  const check = async (state, expected) => {
    await page.evaluate(payload => window.showVoice({ payload }), state);
    assert.equal(await page.locator('#label').innerText(), expected);
  };
  const talk = { connected: true, speaking: true };
  const whisper = { ...talk, whispering: true };
  await check(talk, 'TALKING');
  await check(whisper, 'WHISPERING');
  await check({ ...whisper, speaking: false }, 'NOT TALKING');
  await check({ ...whisper, muted: true }, 'MUTED');
  await check({ ...whisper, deafened: true }, 'DEAFENED');
  await check({ ...whisper, connected: false }, 'NOT CONNECTED');
  await check(talk, 'TALKING');
});
