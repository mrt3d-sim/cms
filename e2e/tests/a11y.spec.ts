import type { Page } from '@playwright/test';
import { ABOUT, type Cms, HERO, expect, field, hydrated, lost, openTools, pick, share, shared, test, userPath } from '../cms.ts';

/** Every choice of the panel, as in public/a11y.js. */
const ALL = { text: 'larger', read: 'easy', contrast: 'more', motion: 'less', links: 'underline', focus: 'strong', view: 'text', announce: 'off' };
/** What counts on the page: the attributes that the styles read. */
const shown = (page: Page) =>
  page.evaluate(
    (names) => Object.fromEntries(Object.entries(document.documentElement.dataset).filter(([name]) => names.includes(name))),
    Object.keys(ALL),
  );
const button = (page: Page) => page.locator('.a11y-button');
const panel = (page: Page) => page.getByRole('dialog', { name: /^(Aksesibilitas|Accessibility)$/ });

async function open(cms: Cms, path: string, prefs = ''): Promise<Page> {
  const page = await cms.signIn('owner');
  if (prefs) await share(page, cms, prefs);
  await page.goto(path);
  await hydrated(page);
  return page;
}

/** A voice that writes down what it says; each piece takes `ms`. */
const voice = ({ ms, online = false }: { ms: number; online?: boolean }): void => {
  const said: string[] = [];
  let timer = 0;
  const speechSynthesis = {
    getVoices: () => [{ lang: 'id-ID', name: 'Voice', localService: !online, default: true }],
    speak(piece: { text: string; onstart(): void; onend(): void }) {
      said.push(piece.text);
      timer = window.setTimeout(() => {
        piece.onstart();
        timer = window.setTimeout(() => piece.onend(), ms);
      }, 1);
    },
    cancel: () => clearTimeout(timer),
  };
  Object.defineProperty(window, 'speechSynthesis', { value: speechSynthesis });
  class SpeechSynthesisUtterance {
    text: string;
    constructor(text: string) {
      this.text = text;
    }
  }
  Object.assign(window, { said, SpeechSynthesisUtterance });
};

/** Lets the voice read the open page, and gives back what it said. */
async function listen(page: Page): Promise<string[]> {
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Bacakan halaman ini' }).click();
  await expect(page.locator('html')).not.toHaveAttribute('data-speech');
  return page.evaluate(() => (window as unknown as { said: string[] }).said);
}

test('every choice counts at once and before the first paint of the next page, and takes nothing that somebody typed', async ({ cms }) => {
  const page = await open(cms, `${HERO}/edit`, 'theme=dark&lang=en&rate=125');
  const title = field(page, 'hero.title', 'id');
  await title.fill('typed');
  await button(page).click();
  await panel(page).getByRole('radio', { name: 'Very large' }).check();
  for (const one of await panel(page).getByRole('switch').all()) await one.click();
  expect(await shown(page)).toEqual(ALL);
  expect(await shared(page)).toBe(`theme=dark&lang=en&rate=125&${new URLSearchParams(ALL)}`);
  // A menu of the page and a choice made in another tab leave the form as it is.
  await openTools(page);
  await page.locator('.theme-button').click();
  await share(page, cms, 'theme=dark&lang=en&text=large');
  await page.evaluate(() => dispatchEvent(new Event('focus')));
  expect(await shown(page)).toEqual({ text: 'large' });
  await expect(page.locator('.theme-button')).toHaveAttribute('aria-expanded', 'true');
  await expect(title).toHaveValue('typed');

  // Without the files only the script in the head can have set them.
  await share(page, cms, `theme=dark&lang=en&${new URLSearchParams(ALL)}`);
  await page.route('**/*.js', (route) => route.abort());
  await page.goto('/admin/nope');
  expect(await shown(page)).toEqual(ALL);
  await page.unroute('**/*.js');

  await page.goto('/admin/content');
  await button(page).click();
  await expect(panel(page).getByRole('radio', { name: 'Very large' })).toBeChecked();
  await panel(page).getByRole('button', { name: 'Reset all' }).click();
  await expect(panel(page).getByRole('status').last()).toHaveText('All choices are back to how they were.');
  expect(await shown(page)).toEqual({});
  expect(await shared(page)).toBe('theme=dark&lang=en');
});

test('what the device asks for is on and is not kept', async ({ cms }) => {
  const page = await cms.signIn('owner', { reducedMotion: 'reduce', contrast: 'more' });
  expect(await shown(page)).toEqual({ contrast: 'more', motion: 'less' });
  await page.emulateMedia({ reducedMotion: 'no-preference', contrast: 'no-preference' });
  await expect.poll(() => shown(page)).toEqual({});
  expect(await shared(page)).toBeUndefined();
});

test('a new theme fades, and does not with less motion from the panel', async ({ cms }) => {
  const page = await open(cms, '/admin/content');
  await page.evaluate(() => {
    const counted = Object.assign(window, { fades: 0 });
    const start = document.startViewTransition.bind(document);
    document.startViewTransition = (change) => {
      counted.fades += 1;
      return start(change);
    };
  });
  const fades = () => page.evaluate(() => (window as unknown as { fades: number }).fades);
  await pick(page, 'theme', 'Gelap');
  expect(await fades()).toBe(1);
  await button(page).click();
  await panel(page).getByRole('switch', { name: 'Kurangi gerakan' }).check();
  await pick(page, 'theme', 'Terang');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  expect(await fades()).toBe(1);
});

test('the panel with the keyboard alone; Esc stops the voice first, then closes', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await page.addInitScript(voice, { ms: 60_000 });
  await page.goto('/admin/content');
  await hydrated(page);
  await page.locator('.theme-button').focus();
  await page.keyboard.press('Tab');
  await expect(button(page)).toBeFocused();
  await expect(button(page)).toHaveAttribute('aria-expanded', 'false');
  await page.keyboard.press('Enter');
  await expect(button(page)).toHaveAttribute('aria-expanded', 'true');
  await expect(panel(page)).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(panel(page).getByRole('button', { name: 'Tutup' })).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(panel(page).getByRole('button', { name: 'Bacakan halaman ini' })).toBeFocused();
  for (const [key, name, value] of [['ArrowRight', 'Kecepatan', '1,25×'], ['ArrowRight', 'Ukuran teks', 'Besar']] as const) {
    await page.keyboard.press('Tab');
    await page.keyboard.press(key);
    await expect(panel(page).getByRole('group', { name }).getByRole('radio', { name: value, exact: true })).toBeChecked();
  }
  await page.keyboard.press('Tab');
  await page.keyboard.press('Space');
  await expect(panel(page).getByRole('switch', { name: 'Mudah dibaca' })).toBeChecked();
  expect(await shared(page)).toBe('rate=125&text=large&read=easy');

  // The panel makes way for what is read, and opens over it.
  const html = page.locator('html');
  await panel(page).getByRole('button', { name: 'Bacakan halaman ini' }).press('Enter');
  await expect(html).toHaveAttribute('data-speech', 'on');
  await expect(button(page)).toBeFocused();
  await page.keyboard.press('Enter');
  await page.keyboard.press('Escape');
  await expect(html).not.toHaveAttribute('data-speech');
  await expect(panel(page)).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(panel(page)).toBeHidden();
  await expect(button(page)).toBeFocused();

  for (const leave of [() => page.locator('h1').click(), () => page.locator('.account-button').click()]) {
    await button(page).click();
    await expect(panel(page)).toBeVisible();
    await leave();
    await expect(panel(page)).toBeHidden();
  }
});

test('keyboard only on a phone: the popover with language and theme goes when the focus goes on', async ({ cms }) => {
  const page = await open(cms, '/admin/content');
  await page.setViewportSize({ width: 390, height: 844 });
  const tools = page.locator('.header-tools');
  for (const [keys, control, opened] of [
    [['Shift+Tab'], button(page), panel(page)],
    [['Tab', 'Tab', 'Tab'], page.locator('.account-button'), page.locator('.account-menu')],
  ] as const) {
    await page.locator('.header-toggle').press('Enter');
    await expect(tools).toBeVisible();
    for (const key of keys) await page.keyboard.press(key);
    await expect(control).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(opened).toBeVisible();
    await expect(tools).toBeHidden();
    await page.keyboard.press('Escape');
    await expect(control).toBeFocused();
  }
});

test('"Bacakan" reads titles, labels and what is published, never a field or the menu of a row', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await page.addInitScript(voice, { ms: 1 });
  const saidOn = async (path: string): Promise<string[]> => {
    await page.goto(path);
    await hydrated(page);
    for (const area of await page.locator('main :is(textarea, [contenteditable=true]):visible').all()) await area.fill('typed');
    return listen(page);
  };
  const list = await saidOn('/admin/content');
  // A row of a table comes in one go.
  expect(list).toContain('Navigasi, Tautan di bilah paling atas halaman depan.');
  expect(list.join(' ')).not.toContain('Tindakan');
  expect(await saidOn(HERO)).toContain('Lihat satu stasiun MRT bekerja, dalam 3D');
  for (const [path, label] of [[`${HERO}/edit`, 'Judul hero.title'], [`${ABOUT}/edit`, 'Pembuka']] as const) {
    const said = await saidOn(path);
    expect(said).toContain(label);
    expect(said).toContain('Bahasa Indonesia');
    expect(said.join(' ')).not.toMatch(/typed|Lihat satu stasiun/);
  }
  // Heard without its state a box says nothing, nor does the raw name of a browser: the row goes without them.
  expect(await saidOn('/admin/roles/matrix')).toContain('Lihat content.view');
  const account = (await saidOn(userPath(cms, 'owner'))).join(' ');
  expect(account).toContain('Sesi Anda ini');
  expect(account).not.toContain('Mozilla');
});

test('"Bacakan" leaves out what a refused save shows again, because somebody typed it', async ({ cms }) => {
  const path = '/admin/content/navbar/edit';
  const first = await open(cms, path);
  const second = await first.context().newPage();
  await second.addInitScript(voice, { ms: 1 });
  await second.goto(path);
  const save = async (page: Page, label: string): Promise<void> => {
    await page.locator('summary.row-head').first().click();
    await field(page, 'links[0].label', 'id').fill(label);
    await page.getByRole('button', { name: 'Simpan draf' }).click();
  };
  await save(first, 'saved');
  await expect(first.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  await save(second, 'typed');
  // It stands in the comparison, in the name of the row and in the label of its switch.
  for (const place of ['#differences', '.row-name', '.row .switch']) await expect(second.locator(place).first()).toContainText('typed');
  await hydrated(second);
  const said = (await listen(second)).join(' ');
  expect(said).toContain('owner menyimpan revisi 2');
  expect(said).not.toContain('typed');
});

test('an online voice reads nothing, because pages here show data of visitors: a note says so', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await page.addInitScript(voice, { ms: 1, online: true });
  await page.goto('/admin/feedback');
  await hydrated(page);
  await button(page).click();
  await expect(panel(page)).toContainText('Browser ini hanya punya suara daring. Halaman di sini bisa memuat data pribadi, jadi tidak dikirim');
  await expect(panel(page).getByRole('button', { name: 'Bacakan halaman ini' })).toBeHidden();
  await panel(page).locator('[data-do=speak]').dispatchEvent('click');
  expect(await page.evaluate(() => (window as unknown as { said: string[] }).said)).toEqual([]);
});

for (const lang of ['id', 'en'] as const) {
  test(`320 px, also with the largest text: the header keeps every control and its 44 px, in the order of all apps (${lang})`, async ({ cms }) => {
    const page = await open(cms, '/admin/content');
    await page.setViewportSize({ width: 320, height: 640 });
    for (const prefs of [`lang=${lang}`, `lang=${lang}&text=larger&read=easy`]) {
      await share(page, cms, prefs);
      await page.evaluate(() => dispatchEvent(new Event('focus')));
      const row = await page.locator('.header').evaluate((header) => {
        let before = 0;
        return [...header.querySelectorAll('.brand > a, .header-control')].filter((control) => control.checkVisibility()).map((control) => {
          const { left, right, width, height } = control.getBoundingClientRect();
          const fits = left >= before && right <= innerWidth && width >= 44 && height >= 44;
          before = right;
          return `${control.classList[control.classList.length - 1] ?? 'mark'} ${fits}`;
        });
      });
      expect(row, prefs).toEqual(['mark true', 'brand-name true', 'a11y-button true', 'header-toggle true', 'account-button true']);
    }
    await openTools(page);
    for (const menu of ['lang', 'theme']) await page.locator(`.${menu}-button`).click();
    expect(await page.evaluate(lost, '.header')).toEqual([]);
  });
}

// 640 × 400 is a window of 1280 × 800 at 200 %.
for (const [width, height] of [[320, 640], [390, 844], [640, 400], [1280, 800]] as const) {
  test(`with the largest text every control is in reach and shows its strong focus ring, ${width}x${height}`, async ({ cms }) => {
    test.slow();
    const page = await open(cms, '/admin/content', 'text=larger&read=easy&focus=strong');
    await page.setViewportSize({ width, height });
    for (const path of ['/admin/users', `${HERO}/edit`, `${ABOUT}/edit`, '/admin/roles/matrix']) {
      await page.goto(path);
      await hydrated(page);
      // A key was the last thing used, so the focus shows.
      await page.keyboard.press('Tab');
      const hidden = await page.evaluate(() => {
        const edge = (selector: string): DOMRect => document.querySelector(selector)!.getBoundingClientRect();
        const found: string[] = [];
        for (const control of document.querySelectorAll<HTMLElement>('main :is(a, summary, button:enabled, input:enabled:not([type=hidden]), [contenteditable=true])')) {
          // A link in a text that is being edited takes no focus.
          if (!control.checkVisibility() || control.parentElement!.closest('[contenteditable=true]')) continue;
          control.focus();
          const ring = control.matches('.rich-edit') ? control.parentElement! : control;
          const { left, right, top, bottom } = control.getBoundingClientRect();
          const [above, below] = [edge('.header').bottom, Math.min(edge('.disclaimer').top, innerWidth < 600 ? edge('.rail').top : innerHeight)];
          // A long text does not fit as a whole, and a browser moves a table sideways only for what hardly shows.
          const seen = Math.min(bottom, below) - Math.max(top, above) >= Math.min(bottom - top, 40) - 1 && right > 16 && left < innerWidth - 16;
          if (!seen || getComputedStyle(ring).outlineWidth !== '4px') found.push(`${control.className} ${control.id} ${control.textContent!.trim()}`);
        }
        return found;
      });
      expect(hidden, path).toEqual([]);
    }
    await button(page).click();
    await expect(panel(page)).toBeInViewport({ ratio: 1 });
  });
}
