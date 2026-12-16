#!/usr/bin/env python3
"""Bounded per-run JSONL diagnostics. No raw subprocess text or personal paths."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import math
import os
from pathlib import Path
import re
import stat
import uuid

SCHEMA = 'vodka-v8-ntc-journal-v1'
STAGES = {'preflight', 'identity', 'cache_lookup', 'input', 'tool', 'encode', 'decode',
          'validate', 'publish', 'fallback', 'finish'}
MODES = {'external', 'mock', 'preflight'}
OUTCOMES = {'start', 'ok', 'error', 'hit', 'miss', 'fallback', 'skipped'}
TERMINAL = {'ok', 'error', 'fallback'}
CODES = {
    'vendor_missing': 'Не найден допущенный внешний ntc-cli; сверьте квитанцию установки.',
    'vendor_identity': 'Не совпал ожидаемый SHA-256 или версия ntc-cli.',
    'vendor_exit': 'Внешняя команда завершилась ошибкой; проверьте код возврата и следом локальную диагностику инструмента.',
    'timeout': 'Истёк лимит времени на этапе; незавершённый результат не опубликован.',
    'cuda_unavailable': 'Инструмент не подтвердил нужное устройство CUDA или выбранный режим.',
    'input_invalid': 'Манифест, хеш или формат входного материала не прошёл проверку.',
    'input_changed': 'Вход изменился между проверками; не смешивайте файлы разных прогонов.',
    'output_invalid': 'Результат отсутствует, повреждён или не совпадает с заявленным форматом и размером.',
    'cache_invalid': 'Контрольные суммы или структура записи кэша не совпали; исходник остаётся доступен.',
    'cache_miss': 'Запись с такой идентичностью ещё не опубликована.',
    'verified_hit': 'Запись найдена и проверена по хешам; кодирование не повторялось.',
    'publish_conflict': 'Публикация записи столкнулась с другим процессом или существующим путём; перезаписи не было.',
    'io_error': 'Операция файла не завершена; проверьте локальный доступ или свободное место.',
    'original_preserved': 'Исходный материал не менялся; режим NTC не принят.',
    'unsupported_backend': 'Выбранный способ не является поддержанным путём этой проверки.',
    'unverified_receipt': 'Нет подтверждения режима и связанного результата; это не успешный NTC-прогон.',
    'unexpected_failure': 'Причину не удалось надёжно классифицировать; смотрите проверяемый этап и код выхода.',
}
IDENT = re.compile(r'[a-z][a-z0-9_-]{0,47}\Z', re.ASCII)
HEX = re.compile(r'[0-9a-f]{64}\Z')
RUN_ID = re.compile(r'[0-9a-f]{32}\Z')
MAX_ROWS = 192
MAX_LINE = 1024
MAX_TOTAL = MAX_ROWS * MAX_LINE
BASE_KEYS = {'schema', 'run_id', 'seq', 'utc', 'stage', 'outcome'}
OPTIONAL = {'code', 'material', 'exit_code', 'elapsed_ms', 'bytes_count'}


def _regular(path: Path, folder: bool) -> None:
    info = path.lstat()
    right = stat.S_ISDIR(info.st_mode) if folder else stat.S_ISREG(info.st_mode)
    if not right or stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & 0x400:
        raise ValueError('journal path must be ordinary and not redirected')


def _ancestors(path: Path) -> None:
    for parent in reversed(path.parents):
        _regular(parent, True)


def _event_fields(stage, outcome, code=None, material=None, exit_code=None, elapsed_ms=None, bytes_count=None):
    if stage not in STAGES or outcome not in OUTCOMES:
        raise ValueError('unknown journal stage/outcome')
    if stage == 'finish' and outcome not in TERMINAL:
        raise ValueError('invalid terminal outcome')
    if code is not None and (not isinstance(code, str) or code not in CODES):
        raise ValueError('unknown journal reason')
    if outcome in {'error', 'fallback'} and code is None:
        raise ValueError('journal errors/fallbacks require a stable reason')
    if material is not None and (not isinstance(material,str) or not IDENT.fullmatch(material)):
        raise ValueError('material must be a short logical identifier, not a path')
    if exit_code is not None and (type(exit_code) is not int or not -(2**31) <= exit_code < 2**32):
        raise ValueError('bad exit code')
    if elapsed_ms is not None and (type(elapsed_ms) not in {int,float} or not 0 <= elapsed_ms <= 86_400_000 or not math.isfinite(elapsed_ms)):
        raise ValueError('bad elapsed milliseconds')
    if bytes_count is not None and (type(bytes_count) is not int or not 0 <= bytes_count < 2**63):
        raise ValueError('bad byte count')
    vals = dict(code=code, material=material, exit_code=exit_code, elapsed_ms=elapsed_ms, bytes_count=bytes_count)
    return {k:v for k,v in vals.items() if v is not None}


class Journal:
    def __init__(self, directory, *, mode, cache_key=None):
        if mode not in MODES or (cache_key is not None and (not isinstance(cache_key,str) or not HEX.fullmatch(cache_key))):
            raise ValueError('bad journal metadata')
        directory = Path(os.path.abspath(directory))
        _ancestors(directory)
        directory.mkdir(mode=0o700, exist_ok=True)
        _regular(directory, True)
        self.run_id = uuid.uuid4().hex
        self.path = directory / ('ntc-' + self.run_id + '.jsonl')
        self._file = self.path.open('xb')
        self._seq = 0
        self._terminal = False
        self._failed = False
        header = {'mode': mode}
        if cache_key is not None:
            header['cache_key'] = cache_key
        try:
            self._write('start', 'start', header)
        except BaseException:
            self._file.close()
            raise

    def _write(self, stage, outcome, fields):
        if self._file.closed or self._terminal or self._seq >= MAX_ROWS:
            raise ValueError('journal closed or full')
        next_seq = self._seq + 1
        row = dict(schema=SCHEMA, run_id=self.run_id, seq=next_seq,
                   utc=datetime.now(timezone.utc).isoformat(timespec='milliseconds').replace('+00:00','Z'),
                   stage=stage, outcome=outcome, **fields)
        data = (json.dumps(row,sort_keys=True,ensure_ascii=True,allow_nan=False,separators=(',',':'))+'\n').encode('ascii')
        if len(data)>MAX_LINE:
            raise ValueError('journal record too large')
        self._file.write(data)
        self._file.flush()
        self._seq = next_seq
        if outcome == 'error':
            self._failed = True
        if stage == 'finish':
            self._terminal = True

    def event(self, stage, outcome, code=None, material=None, exit_code=None, elapsed_ms=None, bytes_count=None):
        fields = _event_fields(stage, outcome, code, material, exit_code, elapsed_ms, bytes_count)
        if stage == 'finish' and outcome == 'ok' and self._failed:
            raise ValueError('a failed attempt cannot close as success')
        self._write(stage, outcome, fields)

    def close(self):
        self._file.close()

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, tb):
        self.close()
        return False


def _unique(pairs):
    obj = {}
    for k,v in pairs:
        if k in obj:
            raise ValueError('duplicate journal field')
        obj[k] = v
    return obj


def read_summary(path):
    path = Path(os.path.abspath(path))
    _ancestors(path)
    _regular(path, False)
    with path.open('rb') as f:
        data=f.read(MAX_TOTAL+1)
    if len(data)>MAX_TOTAL:
        raise ValueError('journal exceeds size limit')
    lines=data.split(b'\n')
    trailing=lines.pop()
    if len(trailing)>=MAX_LINE or not lines or len(lines)>MAX_ROWS:
        raise ValueError('bad journal length')
    run_id=mode=None
    failed=terminal=None
    for pos,line in enumerate(lines,1):
        if terminal is not None or not 0<len(line)<MAX_LINE:
            raise ValueError('record after terminal or invalid record length')
        try:
            row=json.loads(line.decode('ascii'), object_pairs_hook=_unique)
            if not isinstance(row,dict) or not BASE_KEYS<=row.keys() or row.get('schema')!=SCHEMA or type(row.get('seq')) is not int or row['seq']!=pos:
                raise ValueError('bad journal record/schema/sequence')
            stamp=row['utc']
            if not isinstance(stamp,str) or not stamp.endswith('Z'):
                raise ValueError('bad journal timestamp')
            datetime.fromisoformat(stamp[:-1]+'+00:00')
            if pos==1:
                run_id=row['run_id']; mode=row.get('mode'); key=row.get('cache_key')
                if not isinstance(run_id,str) or not RUN_ID.fullmatch(run_id) or mode not in MODES or row['stage']!='start' or row['outcome']!='start' or row.keys()-BASE_KEYS-{'mode','cache_key'}:
                    raise ValueError('bad journal header')
                if key is not None and (not isinstance(key,str) or not HEX.fullmatch(key)):
                    raise ValueError('bad cache key')
                continue
            if row['run_id']!=run_id or row.keys()-BASE_KEYS-OPTIONAL:
                raise ValueError('bad journal ID or fields')
            _event_fields(row['stage'],row['outcome'],**{k:row[k] for k in OPTIONAL if k in row})
            if row['outcome']=='error' and failed is None:
                failed={k:row[k] for k in ('stage','material','code','exit_code','seq') if k in row}
                failed['hint']=CODES[row['code']]
            if row['stage']=='finish':
                if row['outcome']=='ok' and failed is not None:
                    raise ValueError('invalid successful journal')
                terminal={k:row[k] for k in ('stage','outcome','code','seq') if k in row}
        except (json.JSONDecodeError,UnicodeError,TypeError,KeyError) as e:
            raise ValueError('invalid journal record') from e
    if trailing and terminal is not None:
        raise ValueError('data after terminal journal record')
    return dict(schema=SCHEMA, run_id=run_id, mode=mode, records=len(lines), truncated_tail=bool(trailing),
                status=(terminal or {}).get('outcome','interrupted'), first_error=failed, last_complete=terminal)


def main():
    a=argparse.ArgumentParser(description=__doc__)
    a.add_argument('journal',type=Path,help='one local NTC journal (.jsonl)')
    p=a.parse_args()
    try:
        print(json.dumps(read_summary(p.journal),ensure_ascii=False,indent=2,allow_nan=False))
    except (OSError,ValueError):
        a.error('journal unavailable or invalid; inspect the file locally')


if __name__=='__main__':
    main()
