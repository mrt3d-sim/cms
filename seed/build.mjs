// One-time tool: writes today's texts and facts of ../web as a bundle. In M6 the bundle becomes the source and this goes.
// node seed/build.mjs > seed/bundle.json   (Node 24 or newer, which runs the TypeScript file as it is)
import { readFileSync } from 'node:fs';
import { FACT_GROUPS, SOURCES } from '../../web/src/data/station-facts.ts';

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const id = JSON.parse(read('../../web/src/i18n/id.json'));
const en = JSON.parse(read('../../web/src/i18n/en.json'));

const text = (key) => ({ id: id[key], en: en[key] });
const keys = [...read('../src/content.rs').matchAll(/^ {4}text\("\w+", "([\w.]+)", \d+\),$/gm)];

const bundle = {
  schema_version: 1,
  texts: Object.fromEntries(keys.map(([, key]) => [key, text(key)])),
  facts: [
    {
      station_id: 'BHI',
      sources: Object.entries(SOURCES).map(([key, { labelKey, url, accessed }]) => ({
        key,
        label: text(labelKey),
        url,
        accessed,
      })),
      groups: FACT_GROUPS.map((group) => ({
        key: group.id,
        title: text(group.titleKey),
        facts: group.facts.map(({ id: key, labelKey, value, source, noteKey }) => ({
          key,
          label: text(labelKey),
          value: typeof value === 'string' ? { id: value, en: value } : value,
          source,
          ...(noteKey && { note: text(noteKey) }),
        })),
      })),
    },
  ],
};
process.stdout.write(`${JSON.stringify(bundle, null, 2)}\n`);
