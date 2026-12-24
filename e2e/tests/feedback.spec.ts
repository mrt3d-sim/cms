import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { choose, expect, hydrated, test as base } from '../cms.ts';

/** With a check against robots that lets everybody pass, so that the form is open. */
const test = base.extend({
  variables: async ({}, use) => {
    const server = createServer((_, response) => {
      response.writeHead(200, { 'Content-Type': 'application/json' }).end('{"success":true}');
    });
    // All interfaces, because on Linux a container reaches the host at the address of a bridge.
    await new Promise<void>((resolve) => server.listen(0, '0.0.0.0', resolve));
    const url = `http://host.docker.internal:${(server.address() as AddressInfo).port}`;
    await use([`CMS_TURNSTILE_URL=${url}`, 'CMS_TURNSTILE_SITE_KEY=a', 'CMS_TURNSTILE_KEY=b']);
    server.closeAllConnections();
    server.close();
  },
});

test('an entry is sent, read, answered, published and deleted', async ({ cms, request }) => {
  const api = `${cms.origin}/api/v1/feedback`;
  const message = 'Contoh pesan\n<b>baris dua</b>';
  const sent = await request.post(api, {
    // In these tests the landing page is an address of the service itself.
    headers: { Origin: cms.origin },
    data: { kind: 'bug', app: 'viewer', message, public: true, lang: 'id', view: { floor: 'concourse' }, turnstile: 'a' },
  });
  expect(sent.status()).toBe(201);
  const { reference } = (await sent.json()) as { reference: string };
  const state = async () => (await request.get(`${api}/${reference}`)).json();
  const published = async () => ((await (await request.get(api)).json()) as { entries: { message: string }[] }).entries;

  const page = await cms.signIn('owner');
  await page.getByRole('navigation', { name: 'Halaman' }).getByRole('link', { name: 'Masukan' }).click();
  await page.getByRole('link', { name: 'Contoh pesan <b>baris dua</b>' }).click();
  // As it was typed: the line break shows, and the tag is text.
  expect(await page.locator('.as-typed').innerText()).toBe(message);
  // The same word in both languages, and one of the two is hidden.
  await expect(page.getByText('Concourse').filter({ visible: true })).toHaveCount(1);

  await hydrated(page);
  await choose(page, page.locator('#status'), 'Akan dikerjakan');
  const note = 'A & B <c> &amp; d';
  await page.locator('#note').fill(note);
  await page.getByRole('button', { name: 'Simpan status dan catatan' }).click();
  await expect(page.locator('.toast')).toContainText('Status dan catatan disimpan.');
  await hydrated(page);
  await expect(page.locator('#note')).toHaveValue(note);
  expect(await state()).toMatchObject({ status: 'planned', published: false });
  expect(await published()).toEqual([]);

  const confirm = async (name: string): Promise<void> => {
    await hydrated(page);
    await page.getByRole('link', { name, exact: true }).click();
    await page.getByRole('dialog').getByRole('button', { name, exact: true }).click();
  };
  await confirm('Terbitkan');
  await expect(page.locator('.toast')).toContainText('sekarang tampil di halaman depan');
  expect(await published()).toMatchObject([{ message }]);
  await confirm('Tarik');
  await expect(page.locator('.toast')).toContainText('tidak lagi tampil di halaman depan');
  expect(await published()).toEqual([]);

  await confirm('Hapus masukan');
  await expect(page.locator('.toast')).toContainText('Masukan itu dihapus.');
  await expect(page.getByText('Belum ada masukan.')).toBeVisible();
  expect((await request.get(`${api}/${reference}`)).status()).toBe(404);
});
