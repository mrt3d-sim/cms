import { choose, expect, field, hydrated, publish, test } from '../cms.ts';

const CONTENT = '/admin/content';

for (const javaScriptEnabled of [true, false]) {
  test(`navbar, cards, story and footer are edited and published (JavaScript: ${javaScriptEnabled})`, async ({ cms }) => {
    test.slow();
    const page = await cms.signIn('owner', { javaScriptEnabled });
    const input = (name: string) => page.locator(`[id="${name}"]`);
    const save = async (rev: number): Promise<void> => {
      await page.getByRole('button', { name: 'Simpan draf' }).click();
      await expect(page.locator('.toast')).toContainText(`Tersimpan sebagai revisi ${rev}.`);
    };

    const pick = async (name: string, option: string, value: string): Promise<void> => {
      if (javaScriptEnabled) await choose(page, input(name), option);
      else await input(name).selectOption(value);
    };
    const open = async (path: string): Promise<void> => {
      await page.goto(path);
      if (javaScriptEnabled) await hydrated(page);
    };

    // A link of the navbar: added, filled, moved up, and another one hidden.
    await open(`${CONTENT}/navbar/edit`);
    await page.getByRole('button', { name: 'Tambah tautan' }).click();
    await expect(input('links[4].key')).toBeFocused();
    await input('links[4].key').fill('facts');
    await field(page, 'links[4].label', 'id').fill('Fakta');
    await field(page, 'links[4].label', 'en').fill('Facts');
    await pick('links[4].app', 'Alamat lain', '');
    await input('links[4].href').fill('//example.org');
    await page.getByRole('button', { name: 'Naikkan Tautan 5' }).click();
    await expect(input('links[3].key')).toHaveValue('facts');
    await save(2);
    await expect(input('links[3].href')).toHaveAccessibleDescription(/Pakai alamat https/);
    await input('links[3].href').fill('/#facts');
    await input('links[2].visible').uncheck();
    await save(3);
    await expect(page.getByText('Masalah yang menghalangi')).toHaveCount(0);
    await expect(page.locator('[id="links[2]"]')).toContainText('Dokumentasi API');

    await open(`${CONTENT}/story_order/edit`);
    await page.getByRole('button', { name: 'Turunkan Tampilan 3D' }).click();
    await expect(page.getByRole('button', { name: 'Turunkan Tampilan 3D' })).toBeFocused();
    await expect(page.getByRole('button', { name: /^Hapus/ })).toHaveCount(0);
    await save(2);

    await open(`${CONTENT}/app_links/edit`);
    await page.getByRole('button', { name: 'Hapus CMS' }).click();
    await page.locator('[id="cards[0]"] summary').click();
    await field(page, 'cards[0].description', 'id').fill('Stasiun dalam 3D.');
    await save(2);

    await open(`${CONTENT}/footer/edit`);
    await page.locator('[id="groups[2]"]').getByRole('button', { name: 'Tambah tautan' }).click();
    await input('groups[2].links[3].key').fill('run');
    await field(page, 'groups[2].links[3].label', 'id').fill('Cara menjalankan');
    await field(page, 'groups[2].links[3].label', 'en').fill('How to run');
    await pick('groups[2].links[3].app', 'Alamat lain', '');
    await input('groups[2].links[3].href').fill('https://github.com/mrt3d-sim/web#readme');
    await input('footer.instagram').fill('https://www.instagram.com/someone');
    await save(2);
    await page.goto(`${CONTENT}/footer`);
    await expect(page.locator('.link-list li', { hasText: 'Cara menjalankan' })).toContainText('https://github.com/mrt3d-sim/web#readme');

    await page.goto('/admin/publish');
    await expect(page.locator('[data-document=navbar]')).toContainText('Tautan api-docs — Tampil di halaman');
    await publish(page, 2, javaScriptEnabled);
    await expect(page.locator('.toast')).toContainText('Rilis 2 sudah terbit.');
    const bundle = await fetch(`${cms.origin}/api/v1/releases/latest`).then((response) => response.json());
    expect(bundle.navbar.map((link: { key: string; visible: boolean }) => [link.key, link.visible])).toEqual([
      ['viewer', true],
      ['dashboard', true],
      ['api-docs', false],
      ['facts', true],
      ['cms', false],
    ]);
    expect(bundle.navbar[3].target).toEqual({ href: '/#facts' });
    expect(bundle.story_order).toEqual(['clock', 'view', 'incident', 'dashboard']);
    expect(bundle.app_links).toHaveLength(3);
    expect(bundle.app_links[0].description.id).toBe('Stasiun dalam 3D.');
    expect(bundle.footer.groups[2].links[3].key).toBe('run');
    expect(bundle.footer.profiles).toEqual({
      github_org: 'https://github.com/mrt3d-sim',
      github: 'https://github.com/didapatria',
      instagram: 'https://www.instagram.com/someone',
    });
  });
}

test('the mark leads to the landing page in the same tab, and the name of the admin to its start', async ({ cms }) => {
  const page = await cms.signIn('viewer');
  await page.getByRole('link', { name: 'Admin', exact: true }).click();
  await expect(page).toHaveURL(`${cms.origin}/admin/content`);
  await hydrated(page);
  await page.getByRole('link', { name: 'MRT3D Sim, halaman depan' }).click();
  await expect(page).toHaveURL(`${cms.origin}/healthz?theme=system&lang=id`);
  expect(page.context().pages()).toHaveLength(1);
});
