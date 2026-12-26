import type { Locator, Page } from '@playwright/test';
import { HERO, PAGES, STATION, choose, expect, field, hydrated, publish, test, userPath } from '../cms.ts';

const CONTENT = '/admin/content';
const open = async (page: Page, path: string): Promise<void> => {
  await page.goto(path);
  await hydrated(page);
};
const names = (page: Page): Locator => page.locator('.rows > .row .row-name b');

test('the listbox works like a select, with the keyboard alone', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await open(page, `${CONTENT}/navbar/edit`);
  // No native select is in sight on any page that has one.
  for (const path of [`${CONTENT}/navbar/edit`, `${STATION}/edit`, '/admin/revisions', '/admin/users', '/admin/audit']) {
    await open(page, path);
    expect(await page.locator('select').count(), path).toBeGreaterThan(0);
    await expect(page.locator('select:visible'), path).toHaveCount(0);
  }

  await open(page, `${CONTENT}/navbar/edit`);
  await page.locator('summary.row-head').first().click();
  const button = page.locator('[id="links[0].app"]');
  const value = page.locator('select[name="links[0].app"]');
  const active = async (): Promise<string> => {
    const id = await button.getAttribute('aria-activedescendant');
    return page.locator(`[id="${id}"]`).innerText();
  };
  await expect(page.getByLabel('Tujuan').first()).toHaveRole('combobox');
  await button.focus();
  await page.keyboard.press('ArrowDown');
  await expect(button).toHaveAttribute('aria-expanded', 'true');
  await expect(page.getByRole('option', { selected: true })).toHaveText('Tampilan 3D', { useInnerText: true });
  await page.keyboard.press('End');
  expect(await active()).toBe('Alamat lain');
  await page.keyboard.press('ArrowDown');
  expect(await active()).toBe('Alamat lain');
  await page.keyboard.press('Home');
  expect(await active()).toBe('Tampilan 3D');
  // Letters go to the first option that starts with them.
  await page.keyboard.type('dok');
  expect(await active()).toBe('Dokumentasi API');
  await page.keyboard.press('Escape');
  await expect(button).toHaveAttribute('aria-expanded', 'false');
  await expect(button).toBeFocused();
  await expect(value).toHaveValue('viewer');
  await expect(page.getByText('Belum disimpan')).toBeHidden();

  await page.keyboard.press('Space');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(value).toHaveValue('dashboard');
  await expect(button).toHaveText('Dasbor', { useInnerText: true });
  await expect(page.getByText('Belum disimpan')).toBeVisible();
  // Tab chooses and goes on.
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Tab');
  await expect(value).toHaveValue('api-docs');
  await expect(button).not.toBeFocused();
  await choose(page, button, 'Admin CMS');
  await page.locator('.bar .btn-primary').click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  expect(cms.sql("SELECT body->0->'target'->>'app' FROM cms.drafts WHERE document = 'navbar'")).toBe('cms');
});

test('rows move by button and by dragging, are read out, and the save keeps the order', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await open(page, `${CONTENT}/story_order/edit`);
  const spoken = page.locator('#spoken');
  await expect(names(page)).toHaveText(['Tampilan 3D', 'Satu waktu acuan', 'Insiden', 'Dasbor'], { useInnerText: true });

  const up = page.getByRole('button', { name: 'Naikkan Dasbor' });
  await up.focus();
  await page.keyboard.press('Enter');
  await expect(spoken).toHaveText('Dasbor dipindah ke posisi 3 dari 4');
  await expect(up).toBeFocused();
  await page.keyboard.press('Space');
  await expect(spoken).toHaveText('Dasbor dipindah ke posisi 2 dari 4');

  const first = page.getByRole('button', { name: 'Naikkan Tampilan 3D' });
  await expect(first).toHaveAttribute('aria-disabled', 'true');
  await first.click({ force: true });
  await expect(names(page).first()).toHaveText('Tampilan 3D', { useInnerText: true });

  // By its handle, to the top.
  const drag = async (from: number, to: number): Promise<void> => {
    const handle = await page.locator('.handle').nth(from).boundingBox();
    const target = await page.locator('.row').nth(to).boundingBox();
    if (!handle || !target) throw new Error('no rows');
    await page.mouse.move(handle.x + 8, handle.y + 12);
    await page.mouse.down();
    await page.mouse.move(handle.x + 12, target.y + 4, { steps: 6 });
  };
  await drag(3, 0);
  await expect(page.locator('.row[data-dragging]')).toHaveCount(1);
  await expect(page.locator('.row').first()).toHaveAttribute('data-drop', 'before');
  await page.mouse.up();
  await expect(spoken).toHaveText('Insiden dipindah ke posisi 1 dari 4');
  // Escape puts it back.
  await drag(2, 0);
  await page.keyboard.press('Escape');
  await page.mouse.up();
  const order = ['Insiden', 'Tampilan 3D', 'Dasbor', 'Satu waktu acuan'];
  await expect(names(page)).toHaveText(order, { useInnerText: true });

  await page.locator('.bar .btn-primary').click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  await expect(names(page)).toHaveText(order, { useInnerText: true });
  const saved = cms.sql("SELECT body FROM cms.drafts WHERE document = 'story_order'");
  expect(JSON.parse(saved)).toEqual(['incident', 'view', 'dashboard', 'clock']);
});

test('a finger drags a row, and what is inside a moved row stays with it', async ({ cms }) => {
  const page = await cms.signIn('owner', { hasTouch: true });
  await open(page, `${CONTENT}/footer/edit`);
  // A group moves with its links, and an unsaved text too.
  await field(page, 'groups[1].title', 'id').fill('Aplikasi');
  await page.locator('[id="groups[1]"] > .row-tools').getByRole('button', { name: /^Naikkan/ }).click();
  await expect(field(page, 'groups[0].title', 'id')).toHaveValue('Aplikasi');
  const keys = page.locator('input[name^="groups[0].links["][name$=".key"]');
  const before = await keys.evaluateAll((all) => all.map((one) => (one as HTMLInputElement).value));
  expect(before[0]).toBe('viewer');

  const row = page.locator('[id="groups[0].links[0]"]');
  const handle = row.locator('.handle');
  await handle.scrollIntoViewIfNeeded();
  const start = await handle.boundingBox();
  const end = await page.locator('[id="groups[0].links[1]"]').boundingBox();
  if (!start || !end) throw new Error('no rows');
  const touch = await page.context().newCDPSession(page);
  const at = (x: number, y: number) => ({ touchPoints: [{ x, y }] });
  const x = start.x + start.width / 2;
  await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', ...at(x, start.y + 10) });
  for (const part of [0.3, 0.6, 1]) {
    const y = start.y + 10 + part * (end.y + end.height - 4 - start.y - 10);
    await touch.send('Input.dispatchTouchEvent', { type: 'touchMove', ...at(x, y) });
  }
  await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  const moved = [before[1], before[0], ...before.slice(2)];
  await expect
    .poll(() => keys.evaluateAll((all) => all.map((one) => (one as HTMLInputElement).value)))
    .toEqual(moved);

  await page.locator('.bar .btn-primary').click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  const saved = cms.sql("SELECT jsonb_path_query_array(body::jsonb, '$.groups[0].links[*].key') FROM cms.drafts WHERE document = 'footer'");
  expect(JSON.parse(saved)).toEqual(moved);
});

test('the menus have the keys of a menu', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await open(page, '/admin/users');
  const account = page.locator('.account-button');
  await account.focus();
  await page.keyboard.press('Enter');
  const item = (name: string) => page.getByRole('menuitem', { name, exact: true });
  await expect(item('Akun saya')).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(item('Admin')).toBeFocused();
  await page.keyboard.press('End');
  await expect(item('Keluar')).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(item('Akun saya')).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(item('Akun saya')).toBeHidden();
  await expect(account).toBeFocused();

  const more = page.getByRole('row', { name: 'viewer' }).locator('.more-menu > summary');
  await more.click();
  await expect(item('Ubah')).toBeFocused();
  // In sight, also where the table scrolls.
  await expect(item('Hapus')).toBeInViewport({ ratio: 1 });
  await page.mouse.click(5, 300);
  await expect(item('Ubah')).toBeHidden();
});

test('an account without admin rights has no link to the admin in its menu', async ({ cms }) => {
  const page = await cms.signIn('operator');
  await hydrated(page);
  await page.locator('.account-button').click();
  await expect(page.locator('.account-menu')).toContainText('Operator');
  await expect(page.getByRole('menuitem')).toHaveText([/Akun saya/, /Keluar/]);
  cms.sql("UPDATE auth.users SET display_name = 'Satu Dua' WHERE login = 'viewer'");
  const named = await cms.signIn('viewer');
  await expect(named.locator('.avatar')).toHaveText('SD');
  await expect(named.locator('.account-menu b')).toHaveText('Satu Dua');
});

test('a question is asked in a dialog, with the cancel first, and its page stays', async ({ cms }) => {
  const page = await cms.signIn('owner');
  const viewer = userPath(cms, 'viewer');
  await open(page, viewer);
  const ask = async (): Promise<Locator> => {
    await page.locator('.page-head .more-menu > summary').click();
    await page.getByRole('menuitem', { name: 'Hapus', exact: true }).click();
    return page.getByRole('dialog', { name: 'Hapus akun viewer?' });
  };
  const dialog = await ask();
  await expect(dialog.getByRole('link', { name: 'Batal' })).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(page.locator('.page-head .more-menu > summary')).toBeFocused();
  await (await ask()).getByRole('link', { name: 'Batal' }).click();
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(cms.origin + viewer);
  await (await ask()).getByRole('button', { name: /^Hapus/ }).click();
  await expect(page.locator('.toast')).toContainText('dihapus');

  // When the question cannot be fetched, the browser goes to its page.
  await open(page, userPath(cms, 'editor'));
  await page.route('**/disable', (route) => (route.request().resourceType() === 'fetch' ? route.abort() : route.continue()));
  await page.locator('.page-head .more-menu > summary').click();
  await page.getByRole('menuitem', { name: 'Nonaktifkan', exact: true }).click();
  await expect(page).toHaveURL(/\/disable$/);
  await expect(page.locator('h1')).toHaveText('Nonaktifkan akun editor?', { useInnerText: true });
});

test('a toast is read out and goes away, and a pressed button shows it', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await open(page, `${HERO}/edit`);
  await field(page, 'hero.title', 'id').fill('Judul lain');
  // An answer without a page: the browser stays where it is.
  let sent = 0;
  await page.route('**/hero/edit', (route) => {
    sent += 1;
    return route.fulfill({ status: 204 });
  });
  const save = page.locator('.bar .btn-primary');
  await save.click();
  await expect(save).toHaveAttribute('aria-busy', 'true');
  await save.click();
  expect(sent).toBe(1);
  await page.unroute('**/hero/edit');
  await page.evaluate(() => dispatchEvent(new PageTransitionEvent('pageshow')));
  await expect(save).not.toHaveAttribute('aria-busy');
  await save.click();
  await hydrated(page);
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  await expect(page.locator('#spoken')).toHaveText('Tersimpan sebagai revisi 2.');
  await expect(page.locator('.toast')).toBeHidden({ timeout: 10_000 });
});

test('every page is as wide as the window, with the way back above its title', async ({ cms }, info) => {
  test.skip(info.project.name !== 'desktop', 'sets its own widths');
  test.slow();
  const page = await cms.signIn('owner');
  const indexes = 'content station-facts releases revisions feedback access users roles invitations audit'.split(' ');
  for (const path of PAGES.filter((path) => path !== '/admin/nope')) {
    await page.goto(path);
    const name = path.split('?')[0]?.replace('/admin/', '') ?? '';
    const last = page.locator('.crumbs [aria-current=page]');
    if (indexes.includes(name)) await expect(last, path).toHaveCount(0);
    else await expect(last, path).toHaveText(await page.locator('h1').innerText(), { useInnerText: true });
    for (const width of [1440, 1680, 1920]) {
      await page.setViewportSize({ width, height: 900 });
      const main = await page.locator('main').boundingBox();
      expect(main && main.x + main.width, `${path} at ${width}`).toBe(width);
      const widest = await page
        .locator('main .table-scroll, main .card, main .page-head, main .links')
        .evaluateAll((all) => Math.max(...all.map((one) => one.getBoundingClientRect().right)));
      expect(widest, `${path} at ${width}`).toBeGreaterThanOrEqual(width - 24);
    }
    // No line of a text is longer than 80 characters: what is wider than that has only one line.
    const long = await page.locator('main :is(p:not(.card), textarea):visible').evaluateAll((all) =>
      all
        .filter((one) => {
          const ruler = document.createElement('span');
          ruler.style.cssText = 'position:absolute;width:82ch';
          ruler.style.font = getComputedStyle(one).font;
          document.body.append(ruler);
          const limit = ruler.getBoundingClientRect().width + 22;
          ruler.remove();
          const { lineHeight, paddingTop, paddingBottom } = getComputedStyle(one);
          const height = one.clientHeight - parseFloat(paddingTop) - parseFloat(paddingBottom);
          return one.clientWidth > limit && height > 1.8 * parseFloat(lineHeight);
        })
        .map((one) => one.textContent));
    expect(long, path).toEqual([]);
  }
});

test('at 200 % zoom nothing is cut off', async ({ cms }, info) => {
  test.skip(info.project.name !== 'desktop', 'sets its own width');
  const page = await cms.signIn('owner');
  // 1280 px at 200 %.
  await page.setViewportSize({ width: 640, height: 400 });
  for (const path of PAGES) {
    await page.goto(path);
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), path).toBe(0);
  }
  await open(page, `${CONTENT}/navbar/edit`);
  await page.locator('summary .row-name').first().click();
  await page.locator('[id="links[0].app"]').click();
  await page.keyboard.press('End');
  await expect(page.getByRole('option').last()).toBeInViewport({ ratio: 1 });
});

test('at 200 % zoom the Markdown fields fit too, which show until the scripts run', async ({ cms }, info) => {
  test.skip(info.project.name !== 'desktop', 'sets its own width');
  const page = await cms.signIn('owner', { javaScriptEnabled: false, viewport: { width: 640, height: 400 } });
  await page.goto('/admin/content/page.about/edit');
  await expect(page.locator('textarea').first()).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBe(0);
});

test('reduced motion: nothing moves', async ({ cms }) => {
  const page = await cms.signIn('owner', { reducedMotion: 'reduce' });
  await open(page, `${HERO}/edit`);
  await field(page, 'hero.title', 'id').fill('Tanpa gerak');
  await page.locator('.bar .btn-primary').click();
  await expect(page.locator('.toast')).toBeVisible();
  const long = await page.evaluate(() =>
    document.getAnimations().map((one) => Number(one.effect?.getComputedTiming().duration)).filter((ms) => ms > 1));
  expect(long).toEqual([]);
});

test('a hidden card is published without a script', async ({ cms }) => {
  const page = await cms.signIn('owner', { javaScriptEnabled: false });
  await page.goto(`${CONTENT}/app_links/edit`);
  await page.getByRole('switch', { name: /Dasbor/ }).uncheck();
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  await page.goto('/admin/publish');
  await publish(page, 2, false);
  await expect(page.locator('.toast')).toContainText('Rilis 2 sudah terbit.');
  const bundle = await fetch(`${cms.origin}/api/v1/releases/latest`).then((response) => response.json());
  expect(bundle.app_links.map((card: { visible: boolean }) => card.visible)).toEqual([true, false, true, true]);
});

/** The day in the calendar that has the focus. */
const day = (page: Page): Locator => page.locator('.date-dialog td:focus');

test('the calendar works with the keyboard alone', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await open(page, '/admin/revisions?from=2026-12-16');
  const value = page.getByRole('textbox', { name: 'Dari tanggal' });
  const button = page.locator('.filter', { hasText: 'Dari tanggal' }).locator('.date > button');
  await expect(value).toHaveValue('2026-12-16');
  await expect(button).toHaveAccessibleName('Pilih tanggal , 16 Desember 2026');
  await expect(button).toHaveAttribute('aria-haspopup', 'dialog');
  await expect(page.locator('input[type=date]')).toHaveCount(0);

  await value.focus();
  await page.keyboard.press('Tab');
  await expect(button).toBeFocused();
  await page.keyboard.press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Desember 2026' });
  await expect(dialog).toBeVisible();
  await expect(button).toHaveAttribute('aria-expanded', 'true');
  const title = page.locator('.date-dialog:visible').getByRole('heading');
  await expect(title).toHaveAttribute('aria-live', 'polite');
  await expect(dialog.getByRole('columnheader').first()).toHaveAccessibleName('Senin');
  await expect(dialog.getByRole('gridcell', { selected: true })).toHaveText('16');
  await expect(day(page)).toHaveText('16');

  for (const [key, to, month] of [
    ['ArrowRight', '17', 'Desember 2026'],
    ['ArrowLeft', '16', 'Desember 2026'],
    ['ArrowDown', '23', 'Desember 2026'],
    ['ArrowUp', '16', 'Desember 2026'],
    ['Home', '14', 'Desember 2026'],
    ['End', '20', 'Desember 2026'],
    ['PageUp', '20', 'November 2026'],
    ['PageDown', '20', 'Desember 2026'],
    ['Shift+PageUp', '20', 'Desember 2025'],
    ['Shift+PageDown', '20', 'Desember 2026'],
    ['ArrowDown', '27', 'Desember 2026'],
    ['ArrowDown', '3', 'Januari 2027'],
  ] as const) {
    await page.keyboard.press(key);
    await expect(title, key).toHaveText(month, { useInnerText: true });
    await expect(day(page), key).toHaveText(to);
  }
  await page.keyboard.press('Escape');
  await expect(page.locator('.date-dialog:visible')).toHaveCount(0);
  await expect(button).toBeFocused();
  await expect(value).toHaveValue('2026-12-16');

  for (const [key, to] of [['Enter', '2026-12-17'], ['Space', '2026-12-18']] as const) {
    await page.keyboard.press('Space');
    await expect(day(page)).toBeVisible();
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press(key);
    await expect(button).toBeFocused();
    await expect(value).toHaveValue(to);
  }
  await expect(button).toHaveAccessibleName('Pilih tanggal , 18 Desember 2026');

  // Not modal: Tab leaves it, and it closes.
  await page.keyboard.press('Enter');
  await expect(day(page)).toBeVisible();
  await page.keyboard.press('Tab');
  await expect(page.locator('.date-dialog:visible')).toHaveCount(0);
  // Typing works as in every field, and Enter sends the filter.
  await value.fill('2026-12-01');
  await value.press('Enter');
  await page.waitForURL(/from=2026-12-01/);
});

test('an access date is chosen by pointer, and not after today', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await page.addInitScript(() => localStorage.setItem('lang', 'en'));
  await open(page, `${STATION}/edit`);
  await page.locator('summary.row-head').first().click();
  const value = page.locator('[id="sources[0].accessed"]');
  await expect(page.getByLabel('Date accessed').first()).toHaveValue(await value.inputValue());
  const button = value.locator('xpath=following-sibling::button');
  const dialog = page.locator('.date-dialog:visible');
  await value.fill('');
  await button.click();

  // Without a date it opens at today, in Jakarta as on the server.
  const today = String(new Date(Date.now() + 7 * 3_600_000).getUTCDate());
  await expect(dialog.locator('[aria-current=date]')).toHaveText(today);
  await expect(day(page)).toHaveText(today);
  await page.keyboard.press('ArrowRight');
  await expect(day(page)).toHaveAttribute('aria-disabled', 'true');
  await page.keyboard.press('Enter');
  await day(page).click({ force: true });
  await expect(dialog).toBeVisible();
  await expect(value).toHaveValue('');

  await dialog.getByRole('button', { name: 'Next month' }).click();
  await dialog.getByRole('button', { name: 'Previous month' }).click();
  await dialog.getByRole('button', { name: 'Previous month' }).click();
  await expect(dialog).toBeVisible();
  await dialog.getByRole('gridcell', { name: '12', exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(button).toBeFocused();
  await expect(value).toHaveValue(/^\d{4}-\d{2}-12$/);
  await expect(page.locator('.unsaved .chip')).toBeVisible();

  // A click elsewhere closes it.
  await button.click();
  await expect(dialog).toBeVisible();
  await page.locator('h1').click();
  await expect(dialog).toHaveCount(0);

  // A text that is no date comes back to be corrected.
  await value.fill('17-12-2026');
  await page.locator('.bar .btn-primary').click();
  await hydrated(page);
  await expect(value).toHaveValue('17-12-2026');
  await expect(value).toHaveAttribute('aria-invalid', 'true');
  await expect(value).toHaveAccessibleDescription(/Enter a date like/);
});

test('the calendar stays in the window and clear of the disclaimer', async ({ cms }) => {
  const page = await cms.signIn('owner');
  for (const width of [page.viewportSize()?.width ?? 0, 320]) {
    await page.setViewportSize({ width, height: 700 });
    await open(page, `${STATION}/edit`);
    const rows = page.locator('summary.row-head');
    for (const at of [0, 1]) await rows.nth(at).click({ position: { x: 12, y: 12 } });
    for (const field of await page.locator('.date:visible').all()) {
      for (const block of ['start', 'end'] as const) {
        await field.evaluate((element, to) => element.scrollIntoView({ block: to }), block);
        await field.locator('> button').click();
        const box = await page.locator('.date-dialog:visible').boundingBox();
        const bar = await page.getByTestId('disclaimer').boundingBox();
        if (!box || !bar) throw new Error('both are there');
        expect(box.x, `${width} ${block}`).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width, `${width} ${block}`).toBeLessThanOrEqual(width);
        expect(box.y, `${width} ${block}`).toBeGreaterThanOrEqual(0);
        expect(box.y + box.height, `${width} ${block}`).toBeLessThanOrEqual(bar.y);
        await page.keyboard.press('Escape');
      }
    }
  }
});

test('without scripts a date is the field of the browser, which carries the value', async ({ cms }) => {
  const page = await cms.signIn('owner', { javaScriptEnabled: false });
  await page.goto('/admin/revisions');
  const from = page.locator('#filter-from');
  await expect(from).toHaveAttribute('type', 'date');
  await expect(page.locator('.date > button:visible')).toHaveCount(0);
  await from.fill('2026-12-01');
  await page.getByRole('button', { name: 'Terapkan' }).click();
  await page.waitForURL(/from=2026-12-01/);
  await expect(from).toHaveValue('2026-12-01');
  await page.goto(`${STATION}/edit`);
  const accessed = page.locator('[id="sources[0].accessed"]');
  await expect(accessed).toHaveAttribute('type', 'date');
  await expect(accessed).toHaveAttribute('max', /^\d{4}-\d{2}-\d{2}$/);
});
