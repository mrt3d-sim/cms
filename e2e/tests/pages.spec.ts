import AxeBuilder from '@axe-core/playwright';
import type { Page } from '@playwright/test';
import {
  type Cms,
  DISCLAIMER_EN,
  DISCLAIMER_ID,
  HERO,
  PAGES,
  STATION,
  expect,
  field,
  fillSignIn,
  hydrated,
  openTools,
  test,
  userPath,
} from '../cms.ts';

/** Every address of the interface, and the pages that only a problem shows. */
async function everyPage(page: Page, cms: Cms, look: (name: string) => Promise<void>): Promise<void> {
  const signIn = async (login: string): Promise<void> => {
    await page.context().clearCookies();
    await page.goto('/admin');
    await fillSignIn(page, login);
    await page.waitForURL((url) => url.pathname.startsWith('/admin'));
  };
  await page.goto('/admin?resumed=1');
  await look('not signed in');
  await signIn('operator');
  await look('no access');
  await signIn('viewer');
  await page.goto(HERO);
  await look('only to read');
  await page.goto(`${HERO}/edit`);
  await look('a form only to read');
  await signIn('owner');
  for (const path of PAGES) {
    await page.goto(path);
    await look(path);
  }
  await page.goto(`${HERO}/edit`);
  await page.locator('[id="hero.title.id"]').fill('');
  await page.locator('.bar .btn-primary').click();
  await look('problems');
  await page.goto('/admin/publish');
  await look('blocked');
  await page.goto(HERO);
  await page.locator('main summary').click();
  await look('a document with problems');
  await page.goto(`${STATION}/edit`);
  await page.locator('button[value="add sources"]').click();
  await look('station with problems');

  const editor = userPath(cms, 'editor');
  for (const path of ['', '/edit', '/setup-link', '/disable', '/delete']) {
    await page.goto(editor + path);
    await look(`an account${path}`);
  }
  await page.goto(`${userPath(cms, 'owner')}/delete`);
  await look('a question that would be refused');
  await page.goto('/admin/invitations/new');
  await page.locator('#email').fill('uji@');
  await page.locator('#login').fill('uji');
  await page.locator('input[value="viewer"]').check();
  await page.locator('form .btn-primary').click();
  await look('a form that was refused');
  await page.locator('#email').fill('uji@example.org');
  await page.locator('form .btn-primary').click();
  await expect(page.locator('#link')).toHaveValue(/invitations/);
  await look('a link that is shown once');
  await page.locator('.actions a').first().click();
  await look('an invitation');
  await page.goto(`${page.url()}/revoke`);
  await look('revoke an invitation');
  await page.goto('/admin/roles/matrix');
  await page.locator('input[value="owner users.view"]').scrollIntoViewIfNeeded();
  await page.locator('input[value="editor releases.publish"]').check();
  await look('a changed matrix');
  await page.locator('form .btn-primary').click();
  await look('the differences of the matrix');
  await page.goto('/admin/audit');
  await page.locator('tbody th a').first().click();
  await look('an audit event');
}

for (const lang of ['id', 'en'] as const) {
  test(`the disclaimer is one line in sight on every page, and nothing is too wide (${lang})`, async ({ page, cms }) => {
    test.slow();
    await page.addInitScript((l) => localStorage.setItem('lang', l), lang);
    await everyPage(page, cms, async (name) => {
      const bar = page.getByTestId('disclaimer');
      await expect(bar, name).toHaveText(lang === 'id' ? DISCLAIMER_ID : DISCLAIMER_EN, { useInnerText: true });
      const found = await bar.evaluate(async (element) => {
        // The font of the bar is narrower than the one that stands in for it.
        await document.fonts.ready;
        const box = element.getBoundingClientRect();
        const text = element.querySelector('p')?.getBoundingClientRect();
        const top = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        return {
          bottom: Math.round(innerHeight - box.bottom),
          height: Math.round(box.height),
          onTop: element.contains(top),
          fits: text !== undefined && text.height < 32 && text.right <= innerWidth,
          tooWide: document.documentElement.scrollWidth - innerWidth,
        };
      });
      expect(found, name).toEqual({ bottom: 0, height: 32, onTop: true, fits: true, tooWide: 0 });
    });
  });
}

for (const theme of ['light', 'dark'] as const) {
  test(`axe finds nothing serious on any page (${theme})`, async ({ page, cms }) => {
    // Some 45 pages, each read by axe: on a busy machine far more than `slow` allows.
    test.setTimeout(300_000);
    await page.addInitScript((t) => localStorage.setItem('theme', t), theme);
    const check = async (name: string): Promise<void> => {
      // A menu that fades in has too little contrast for a moment.
      const endless = await page.evaluate(async () => {
        const [all, forever] = [document.getAnimations(), (one: Animation) => one.effect?.getTiming().iterations === Infinity];
        await Promise.all(all.filter((one) => !forever(one)).map((one) => one.finished));
        return all.filter(forever).length;
      });
      expect(endless, name).toBe(0);
      const { violations } = await new AxeBuilder({ page }).analyze();
      const serious = violations.filter((v) => v.impact === 'serious' || v.impact === 'critical');
      const found = serious.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`);
      expect(found, name).toEqual([]);
    };
    await everyPage(page, cms, check);
    await page.goto('/admin');
    await hydrated(page);
    await openTools(page);
    await page.locator('.theme-button').click();
    await check('open menu');
    await page.goto('/admin/users');
    await hydrated(page);
    await page.locator('.account-button').click();
    await check('open account menu');
    await page.locator('.more-menu > summary').first().click();
    await check('open menu of a row');
    await page.getByRole('menuitem').last().click();
    await expect(page.getByRole('dialog')).toBeVisible();
    await check('open dialog');
    await page.keyboard.press('Escape');
    await page.getByRole('combobox').first().click();
    await check('open listbox');
    await page.goto('/admin/audit');
    await hydrated(page);
    await page.locator('.date > button:visible').first().click();
    await expect(page.locator('.date-dialog:visible')).toBeVisible();
    await check('open calendar');
  });
}

test('language and theme: menus, addresses from the other apps, and no flash', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto(`${HERO}/edit?theme=dark&lang=en&saved=1`);
  await expect(page).toHaveURL(/\/hero\/edit\?saved=1$/);
  await expect(page).toHaveTitle('Edit: Hero · MRT3D Sim');
  await expect(page.locator('.notice')).toContainText('Saved as revision 1.');
  await expect(page.getByRole('button', { name: 'Save draft' })).toBeVisible();
  const html = page.locator('html');
  await expect(html).toHaveAttribute('data-theme', 'dark');
  await hydrated(page);

  // What somebody has typed stays.
  const title = field(page, 'hero.title', 'id');
  await title.fill('typed');
  const pick = async (menu: 'lang' | 'theme', item: string): Promise<void> => {
    await openTools(page);
    await page.locator(`.${menu}-button`).click();
    await page.getByRole('menuitemradio', { name: item, exact: true }).click();
    await expect(page.locator(`.${menu}-button`)).toHaveAttribute('aria-expanded', 'false');
  };
  await pick('lang', 'Bahasa Indonesia');
  await expect(html).toHaveAttribute('lang', 'id');
  await expect(page.getByRole('button', { name: 'Simpan draf' })).toBeVisible();
  await expect(title).toHaveValue('typed');
  await pick('theme', 'Terang');
  await expect(html).toHaveAttribute('data-theme', 'light');
  await pick('theme', 'Ikuti sistem');
  await expect(html).not.toHaveAttribute('data-theme');

  // Before the first paint: the head script has run when the body starts.
  await page.evaluate(() => localStorage.setItem('theme', 'dark'));
  await page.addInitScript(() => {
    new MutationObserver((_, observer) => {
      if (!document.body) return;
      document.documentElement.dataset['seen'] = document.documentElement.dataset['theme'] ?? 'none';
      observer.disconnect();
    }).observe(document, { childList: true, subtree: true });
  });
  await page.reload();
  await expect(html).toHaveAttribute('data-seen', 'dark');
});

test('keyboard only: sign in, save, change the theme, publish', async ({ page, cms }) => {
  test.slow();
  const press = async (...keys: string[]): Promise<void> => {
    for (const key of keys) await page.keyboard.press(key);
  };
  /** Tab until the focus is there, so it can be reached and is always visible. */
  const tabTo = async (selector: string): Promise<void> => {
    for (let i = 0; i < 150; i++) {
      await press('Tab');
      if (await page.evaluate((s) => document.activeElement?.matches(s) ?? false, selector)) {
        const ring = await page.evaluate(() => {
          const element = document.activeElement;
          return element ? getComputedStyle(element).outlineStyle : 'none';
        });
        expect(ring, selector).not.toBe('none');
        return;
      }
    }
    throw new Error(`${selector} is out of reach of the Tab key`);
  };

  await page.goto('/admin');
  await expect(page.locator('#login')).toBeFocused();
  await fillSignIn(page, 'owner');
  await page.waitForURL((url) => url.pathname.startsWith('/admin'));
  await hydrated(page);
  await tabTo('.skip-link');
  await press('Enter');
  // The list can be wider than a phone, so the keyboard has to reach what scrolls.
  await tabTo('.table-scroll');
  await tabTo(`tbody a[href="${HERO}"]`);
  await press('Enter');
  await page.waitForURL(`**${HERO}`);
  await hydrated(page);
  await tabTo(`main a[href="${HERO}/edit"]`);
  await press('Enter');
  await page.waitForURL('**/edit');
  await hydrated(page);
  await tabTo('[id="hero.title.id"]');
  await press('ControlOrMeta+a');
  await page.keyboard.type('Judul papan ketik');
  await press('Enter');
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  await hydrated(page);

  if (await page.locator('.header-toggle').isVisible()) {
    await tabTo('.header-toggle');
    await press('Enter');
  }
  await tabTo('.theme-button');
  await press('Enter');
  await expect(page.locator('[data-menu=theme] .menu-item[aria-checked=true]')).toBeFocused();
  await press('ArrowUp', 'Enter');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await expect(page.locator('.theme-button')).toBeFocused();
  await press('Enter', 'Escape');
  await expect(page.locator('.theme-button')).toHaveAttribute('aria-expanded', 'false');

  await page.goto('/admin/publish');
  await hydrated(page);
  await tabTo('.confirm .btn-primary');
  await press('Enter');
  await expect(page.getByRole('dialog').getByRole('button', { name: 'Batal' })).toBeFocused();
  await press('Escape');
  await expect(page.locator('.confirm .btn-primary')).toBeFocused();
  await press('Enter', 'Tab', 'Enter');
  await page.waitForURL('**/admin/releases?published=2');
  expect(cms.sql('SELECT max(id) FROM cms.releases')).toBe('2');
});
