// Convierte los scriptlets y recursos de uBlock Origin al formato de adblock-rust.
// Uso: node scriptlets.mjs <carpeta del repositorio uBlock> <salida.json>
import fs from 'node:fs'; import path from 'node:path'; import { pathToFileURL } from 'node:url';
const [, , ubo, salida] = process.argv, b64 = b => Buffer.from(b).toString('base64');
const { builtinScriptlets } = await import(pathToFileURL(path.resolve(ubo, 'src/js/resources/scriptlets.js')));
const redir = (await import(pathToFileURL(path.resolve(ubo, 'src/js/redirect-resources.js')))).default;
const nombre = d => typeof d === 'string' ? d : d.name;
const mime = { gif: 'image/gif', png: 'image/png', js: 'application/javascript', html: 'text/html', css: 'text/css', json: 'application/json', txt: 'text/plain', xml: 'text/xml', mp3: 'audio/mp3', mp4: 'video/mp4' };
const r = [];
for (const s of builtinScriptlets) r.push({
  name: s.name, aliases: s.aliases ?? [], kind: { mime: s.name.endsWith('.fn') ? 'fn/javascript' : 'application/javascript' },
  content: b64(s.fn.toString()), dependencies: (s.dependencies ?? []).map(nombre), ...(s.requiresTrust ? { permission: 1 } : {}),
});
const ya = new Set(r.flatMap(x => [x.name, ...x.aliases]));
for (const [n, d] of redir) {
  const m = mime[n.split('.').pop()]; if (!m || ya.has(n) || d.params) continue;
  r.push({ name: n, aliases: [d.alias ?? []].flat().filter(a => !ya.has(a)), kind: { mime: m }, content: b64(fs.readFileSync(path.join(ubo, 'src/web_accessible_resources', n))) });
}
fs.writeFileSync(salida, JSON.stringify(r)); console.log(r.length, 'recursos');
