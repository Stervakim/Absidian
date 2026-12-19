import { readFileSync } from 'node:fs';
import { match } from 'node:assert/strict';
import test from 'node:test';

const source = path => readFileSync(new URL('../src-tauri/src/process/' + path, import.meta.url), 'utf8');

test('shader warmup supplies the existing launcher log as the required proof argument', () => {
    match(source('texture_warm.rs'), /\.arg\("warm-v2"\)\s*\.arg\(&config\.paths\.game_dir\)\s*\.arg\(&output\.log_path\)/);
    const runner = source('runner.rs');
    match(runner, /log_path\s*=\s*base\.join\("logs"\)\.join\("launcher\.log"\)/);
    match(runner, /let log = open_launcher_log\(&base\.join\("logs"\)\)\?;/);
    match(runner, /fn open_launcher_log\(logs:[^]+?let path = logs\.join\("launcher\.log"\);[^]+?\.append\(true\)\s*\.open\(path\)/);
    match(runner, /let mut output = Output \{[^}]*\blog,\s*#\[cfg\(windows\)\]\s*log_path,/);
    match(runner, /if kind == Kind::Shaders && config\.launch\.texture_cache_v2\s*\{/);
});
