// 只生成选择的入口。默认同时给按需加载和单文件打包提供候选，页面无需下载全部。
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { brotliCompressSync, gzipSync } from 'node:zlib';
import binaryen from 'binaryen';
import { build } from 'esbuild';

const root = fileURLToPath(new URL('../', import.meta.url));
const dist = join(root, 'web', 'dist');
const cargo = ['--manifest-path', 'native/Cargo.toml', '--locked'];
const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps', ...cargo], { cwd: root }));
const wasm = resolve(metadata.target_directory, 'wasm32-unknown-unknown', 'web', 'league_tools_wasm.wasm');
// Rust 的错误位置会进入 Wasm 数据段。保留可定位的文件名，省去构建机私有路径。
const sysroot = execFileSync(process.env.RUSTC || 'rustc', ['--print', 'sysroot'], { cwd: root, encoding: 'utf8' }).trim();
const cargoHome = process.env.CARGO_HOME || join(homedir(), '.cargo');
const remap = [
  `--remap-path-prefix=${resolve(root)}=.`,
  `--remap-path-prefix=${sysroot}=rust`,
  `--remap-path-prefix=${join(cargoHome, 'registry', 'src')}=crates`,
];
const config = 'target.wasm32-unknown-unknown.rustflags=' + JSON.stringify(remap);
const profiles = new Map([
  ['bin', 'bin'], ['graph', 'graph'],
  ['wpk', 'wpk'], ['bnk', 'bnk'],
  ['wem', 'wem'], ['events', 'events'], ['media', 'media'], ['wad', 'wad'],
  ['audio', 'events,media'], ['all', 'events,media,wad'],
]);
const requested = process.argv.slice(2);
mkdirSync(dist, { recursive: true });
copyFileSync(join(root, 'LICENSE'), join(dist, 'LICENSE'));
copyFileSync(join(root, 'web', 'THIRD_PARTY_NOTICES.txt'), join(dist, 'THIRD_PARTY_NOTICES.txt'));
binaryen.setOptimizeLevel(2);
binaryen.setShrinkLevel(2);
const f = binaryen.Features;
const features = f.MutableGlobals | f.BulkMemory | f.BulkMemoryOpt | f.SignExt |
  f.NontrappingFPToInt | f.Multivalue | f.ReferenceTypes;

// 单文件入口直接嵌入对应的 Wasm。只导入所选工厂，合包也只持有一个实例。
async function inline(name, profile) {
  const parts = profile.split(',');
  const factories = parts.map(part => 'create' + part[0].toUpperCase() + part.slice(1));
  const bindings = parts.map((part, i) => `${part}: await ${factories[i]}(instance)`);
  const contents = `
    import bytes from './dist/${name}.wasm';
    import { instantiate, ${factories.join(', ')} } from './src/index.ts';
    export async function open() {
      const instance = await instantiate(bytes);
      return { ${bindings.join(', ')} };
    }
  `;
  const output = join(dist, name + '.inline.js');
  await build({
    stdin: { contents, resolveDir: join(root, 'web') }, bundle: true, minify: true,
    platform: 'browser', target: 'es2022', format: 'iife', globalName: 'LeagueTools',
    loader: { '.wasm': 'binary' }, outfile: output,
  });
  return readFileSync(output).length;
}

for (const name of requested.length ? requested : profiles.keys()) {
  // 页面可以按实际使用的工厂合包，避免重复加载运行时或带上其他格式。
  const parts = name.split('+');
  if (new Set(parts).size !== parts.length || parts.some(part => !profiles.has(part))) {
    throw new Error('未知或重复的构建入口 ' + name);
  }
  const profile = [...new Set(parts.flatMap(part => profiles.get(part).split(',')))].join(',');
  // 同一工具链对照：仅独立 WEM 用 s 时比 z 小，含目录和图的入口继续用 z。
  const env = name === 'wem' ? { ...process.env, CARGO_PROFILE_WEB_OPT_LEVEL: 's' } : process.env;
  execFileSync('cargo', ['build', ...cargo, '--config', config, '-p', 'league-tools-wasm', '--target',
    'wasm32-unknown-unknown', '--profile', 'web', '--no-default-features',
    '--features', profile], { cwd: root, stdio: 'inherit', env });
  const raw = readFileSync(wasm);
  const module = binaryen.readBinary(raw);
  module.setFeatures(features);
  let result = raw;
  while (true) {
    module.optimize();
    const next = module.emitBinary();
    if (next.length >= result.length) break;
    result = next;
  }
  module.dispose();
  const compiled = await WebAssembly.compile(result);
  if (WebAssembly.Module.imports(compiled).length) throw new Error('出现未预期的 Wasm 宿主依赖');
  writeFileSync(join(dist, name + '.wasm'), result);
  console.log(JSON.stringify({
    entry: name, rust: raw.length, wasm: result.length,
    gzip: gzipSync(result, { level: 9 }).length, brotli: brotliCompressSync(result).length,
    inline: await inline(name, profile),
  }));
}
