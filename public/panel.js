// The button of the accessibility panel (decision 785): a press or the focus elsewhere closes it, and so does Esc, which gives the
// focus back. A plain file and no island, because the panel is the same module in every app. Every page works without this file.
import { a11yPanel } from './a11y.js';

const root = document.querySelector('.a11y-root');
const [button, panel] = root.children;
const setOpen = (open) => {
  panel.hidden = !open;
  button.setAttribute('aria-expanded', String(open));
};
const close = () => {
  setOpen(false);
  button.focus();
};

button.addEventListener('click', () => {
  setOpen(panel.hidden);
  if (!panel.hidden) panel.focus();
});
for (const type of ['pointerdown', 'focusin']) {
  addEventListener(type, (event) => {
    if (!panel.hidden && !root.contains(event.target)) setOpen(false);
  });
}
// On a phone language and theme stand in a popover, and it would cover this panel and the account menu.
addEventListener('focusin', ({ target }) => {
  if (!target.closest('#header-tools, .header-toggle')) document.querySelector('#header-tools').hidePopover?.();
});
root.addEventListener('keydown', (event) => {
  if (event.key !== 'Escape' || panel.hidden) return;
  event.preventDefault();
  close();
});

const about = { id: '/aksesibilitas/', en: '/en/accessibility/' };
a11yPanel(panel, {
  close,
  more: (lang) => new URL(about[lang], document.querySelector('.brand a').href).href,
  // Pages show names and addresses of visitors, so only a voice that the browser calls local reads them (decision 790).
  own: true,
});
