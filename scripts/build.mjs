// Compiles the engine and its simulator to WebAssembly, and gathers the page in site/.
import { execFileSync } from 'node:child_process';
import { copyFileSync, cpSync, mkdirSync, rmSync } from 'node:fs';

const root = new URL('../', import.meta.url);
const target = 'wasm32-unknown-unknown';

execFileSync('cargo', ['build', '--release', '--package', 'relais-wasm', '--target', target, '--jobs', '4'], {
  cwd: root,
  stdio: 'inherit',
});
rmSync(new URL('site/', root), { recursive: true, force: true });
cpSync(new URL('web/', root), new URL('site/', root), { recursive: true });
copyFileSync(new URL(`target/${target}/release/relais_wasm.wasm`, root), new URL('site/relais.wasm', root));
// The figures shown by the page are those of the README files.
cpSync(new URL('data/', root), new URL('site/data/', root), { recursive: true });
mkdirSync(new URL('site/fonts/', root), { recursive: true });
copyFileSync(new URL('node_modules/@fontsource/b612/LICENSE', root), new URL('site/fonts/OFL.txt', root));
for (const [family, weights] of [['b612', [400, 700]], ['b612-mono', [400, 700]]]) {
  for (const weight of weights) {
    const name = `${family}-latin-${weight}-normal.woff2`;
    copyFileSync(new URL(`node_modules/@fontsource/${family}/files/${name}`, root), new URL(`site/fonts/${name}`, root));
  }
}
