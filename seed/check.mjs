// Compares a bundle on stdin with ../web, in both directions. Goes together with build.mjs.
// curl -s localhost:8082/api/v1/releases/1 | node seed/check.mjs
import { readFileSync } from 'node:fs';
import { FACT_GROUPS, SOURCES } from '../../web/src/data/station-facts.ts';

const web = new Map();
const cms = new Map();
const labels = new Set();

for (const lang of ['id', 'en']) {
  const url = new URL(`../../web/src/i18n/${lang}.json`, import.meta.url);
  const catalog = JSON.parse(readFileSync(url, 'utf8'));
  const label = (key) => (labels.add(key), catalog[key]);

  for (const [key, source] of Object.entries(SOURCES)) {
    web.set(`source ${key} ${lang}`, [label(source.labelKey), source.url, source.accessed].join('|'));
  }
  for (const [g, group] of FACT_GROUPS.entries()) {
    web.set(`group ${g} ${lang}`, [group.id, label(group.titleKey)].join('|'));
    for (const [f, fact] of group.facts.entries()) {
      const value = typeof fact.value === 'string' ? fact.value : fact.value[lang];
      const note = fact.noteKey ? label(fact.noteKey) : 'no note';
      const row = [fact.id, label(fact.labelKey), value, fact.source, note];
      web.set(`fact ${g}.${f} ${lang}`, row.join('|'));
    }
  }
  for (const [key, text] of Object.entries(catalog)) {
    // Content by its prefix, but not what the code keeps (decision 176); fact labels are compared above.
    if (!/^(meta|hero|story|what|why|how|facts|links|notFound|footer)\./.test(key)) continue;
    if (labels.has(key) || /^(facts\.accessed|footer\.(source|credit|licence))$/.test(key)) continue;
    web.set(`text ${key} ${lang}`, text);
  }
}

const bundle = JSON.parse(readFileSync(0, 'utf8'));
for (const lang of ['id', 'en']) {
  for (const [key, text] of Object.entries(bundle.texts)) cms.set(`text ${key} ${lang}`, text[lang]);
  for (const station of bundle.facts) {
    if (station.station_id !== 'BHI') throw new Error(`web has no station ${station.station_id}`);
    for (const { key, label, url, accessed } of station.sources) {
      cms.set(`source ${key} ${lang}`, [label[lang], url, accessed].join('|'));
    }
    for (const [g, group] of station.groups.entries()) {
      cms.set(`group ${g} ${lang}`, [group.key, group.title[lang]].join('|'));
      for (const [f, fact] of group.facts.entries()) {
        const row = [fact.key, fact.label[lang], fact.value[lang], fact.source, fact.note?.[lang] ?? 'no note'];
        cms.set(`fact ${g}.${f} ${lang}`, row.join('|'));
      }
    }
  }
}

const different = [...new Set([...web.keys(), ...cms.keys()])].filter((key) => web.get(key) !== cms.get(key));
for (const key of different) console.error(`${key}\n  web: ${web.get(key)}\n  cms: ${cms.get(key)}`);
const count = (kind) => [...web.keys()].filter((key) => key.startsWith(kind)).length;
console.log(
  `${different.length} differences; web has ${count('text')} texts, ${count('fact')} facts, ` +
    `${count('group')} group titles and ${count('source')} sources (Indonesian and English)`,
);
process.exit(different.length ? 1 : 0);
