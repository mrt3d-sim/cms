import { HERO, STATION, choose, expect, test } from '../cms.ts';

/** More saves than a page has rows, from two people over five weeks. */
const SAVES = `
  INSERT INTO cms.revisions (document, rev, schema_version, body, saved_at, author)
  SELECT 'hero', n, 2, (SELECT body FROM cms.revisions WHERE document = 'hero' AND rev = 1),
    '2026-11-01T05:00:00Z'::timestamptz + n * interval '1 day', CASE WHEN n % 2 = 0 THEN 'tester-b' ELSE 'tester-a' END
  FROM generate_series(2, 37) n`;

for (const javaScriptEnabled of [true, false]) {
  test(`sort, filter and page the revisions (JavaScript: ${javaScriptEnabled})`, async ({ cms }) => {
    cms.sql(SAVES);
    const page = await cms.signIn('owner', { javaScriptEnabled });
    await page.goto('/admin/revisions');
    const rows = page.locator('tbody tr');
    const header = (name: string) => page.getByRole('columnheader', { name });
    await expect(rows).toHaveCount(25);
    await expect(page.getByText('Halaman 1 dari 2 · 47 baris')).toBeVisible();
    await expect(header('Disimpan')).toHaveAttribute('aria-sort', 'descending');

    await page.getByRole('link', { name: 'Berikutnya' }).click();
    await expect(rows).toHaveCount(22);
    await page.goBack();
    await expect(rows).toHaveCount(25);

    if (javaScriptEnabled) await choose(page, page.getByLabel('Dokumen'), 'Hero');
    else await page.getByLabel('Dokumen').selectOption('hero');
    await page.getByLabel('Oleh').fill('TESTER-B');
    await page.getByLabel('Dari tanggal').fill('2026-11-05');
    await page.getByLabel('Sampai tanggal').fill('2026-11-09');
    await page.getByRole('button', { name: 'Terapkan' }).click();
    await expect(rows).toHaveText([/Revisi 8/, /Revisi 6/, /Revisi 4/]);
    await expect(page.getByLabel('Oleh')).toHaveValue('TESTER-B');
    await header('Disimpan').getByRole('link').click();
    await expect(header('Disimpan')).toHaveAttribute('aria-sort', 'ascending');
    await expect(rows).toHaveText([/Revisi 4/, /Revisi 6/, /Revisi 8/]);
    // The order stays with another filter.
    await page.getByLabel('Oleh').fill('tester-a');
    await page.getByLabel('Oleh').press('Enter');
    await expect(rows).toHaveText([/Revisi 5/, /Revisi 7/]);

    await page.getByLabel('Oleh').fill('siapa');
    await page.getByRole('button', { name: 'Terapkan' }).click();
    await expect(page.getByText('Tidak ada baris yang cocok dengan filter ini.')).toBeVisible();
    await page.locator('main .empty').getByRole('link', { name: 'Atur ulang' }).click();
    await page.getByRole('link', { name: '100', exact: true }).click();
    await expect(rows).toHaveCount(47);
    await page.getByRole('link', { name: 'Revisi 1', exact: true }).first().click();
    await expect(page.getByText('Ini revisi pertama, jadi semua isinya baru.')).toBeVisible();
  });
}

test('the navigation opens every list, and each document has a page to read', async ({ cms }) => {
  const page = await cms.signIn('viewer', { javaScriptEnabled: false });
  const nav = page.getByRole('navigation', { name: 'Halaman' });
  await expect(nav.getByRole('link')).toHaveText([/Konten/, /Fakta/, /Rilis/, /Revisi/]);
  for (const [item, title, path] of [
    ['Fakta stasiun', 'Fakta stasiun', '/admin/station-facts'],
    ['Rilis', 'Rilis', '/admin/releases'],
    ['Revisi', 'Revisi', '/admin/revisions'],
    ['Konten', 'Konten', '/admin/content'],
  ] as const) {
    await nav.getByRole('link', { name: item, exact: true }).click();
    await expect(page).toHaveURL(cms.origin + path);
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(title, { useInnerText: true });
    await expect(nav.locator('[aria-current=page]')).toHaveCount(1);
  }
  // Above the disclaimer on a phone, beside the page otherwise, and never over the end of the page.
  const bar = await nav.boundingBox();
  const size = page.viewportSize();
  if (!bar || !size) throw new Error('no navigation');
  expect(Math.round(bar.y + bar.height)).toBe(size.height - 32);
  expect(size.width < 600 ? bar.width : bar.width === 64 && bar.y === 52).toBe(size.width < 600 ? size.width : true);

  await page.getByRole('link', { name: 'Hero', exact: true }).click();
  await expect(page).toHaveURL(cms.origin + HERO);
  await expect(page.locator('.field')).toHaveCount(await page.locator('.field h3').count());
  await expect(page.getByRole('link', { name: 'Sunting' })).toHaveCount(0);
  await page.getByRole('table', { name: 'Revisi terakhir' }).getByRole('link', { name: 'Revisi 1' }).click();
  await expect(page).toHaveURL(`${cms.origin}/admin/revisions/hero/1`);
  await page.getByRole('link', { name: 'Buka dokumen' }).click();
  await expect(page).toHaveURL(cms.origin + HERO);

  await page.goto(STATION);
  await expect(page.getByRole('table', { name: 'Fakta' }).getByRole('rowheader').first()).toBeVisible();
  await expect(page.getByRole('table', { name: 'Sumber' })).toContainText('https://');
});

test('a username of 64 characters fits', async ({ cms }) => {
  const long = 'm'.repeat(64);
  cms.sql(`UPDATE auth.users SET login = '${long}' WHERE login = 'owner'`);
  cms.sql(`UPDATE cms.revisions SET author = '${long}'`);
  const page = await cms.signIn('owner', undefined, long);
  for (const path of ['/admin/content', '/admin/revisions', HERO]) {
    await page.goto(path);
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), path).toBe(0);
  }
});
