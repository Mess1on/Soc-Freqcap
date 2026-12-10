import concurrent.futures
import http.client
import json
import sqlite3
import tempfile
import threading
import unittest
from datetime import datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch

from ai import MAX_OUTPUT_TOKENS, TOKEN_RESERVATION, Provider
from server import Application, PREFIX, Server
from store import AI_DAY_LIMIT, BEIJING, LEASE_S, SESSION_S, Store, calendar, digest


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        raw = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.server.calls.append((self.path, self.headers['Authorization'], raw))
        self.server.called.set()
        self.server.gate.wait(5)
        content = {'summary': getattr(self.server,'summary','降低调度频率。'), 'changes': dict(self.server.changes)}
        answer = {'choices': [{'finish_reason': 'stop', 'message': {'content': json.dumps(content)}}]}
        if self.server.include_usage:
            answer['usage'] = self.server.usage
        payload = json.dumps(answer).encode()
        try:
            self.send_response(self.server.code)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
        except OSError:
            pass  # The timeout test intentionally closes this connection first.


class ServiceTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / 'data.db'
        self.now = datetime(2026, 12, 9, 23, 58, tzinfo=BEIJING).timestamp()
        self.store = Store(self.path, lambda: self.now)
        self.model = self.serve(ThreadingHTTPServer(('127.0.0.1', 0), Model))
        self.model.calls, self.model.code = [], 200
        self.model.changes = {'FSM_TICK_S': 3}
        self.model.include_usage = True
        self.model.usage = {'prompt_tokens': 100, 'completion_tokens': 50, 'total_tokens': 150,
                            'prompt_tokens_details': {'cached_tokens': 20},
                            'completion_tokens_details': {'reasoning_tokens': 30}}
        self.model.called = threading.Event()
        self.model.gate = threading.Event()
        self.model.gate.set()
        provider = Provider(f'http://127.0.0.1:{self.model.server_port}/v1', 'fake-test', 'synthetic-key', loopback_http=True)
        self.app = Application(self.store, provider)
        self.server = self.serve(Server(('127.0.0.1', 0), self.app))
        self.credentials = {'username': 'Alice', 'password': 'synthetic passphrase'}
        status, data = self.http('/auth/register', self.credentials)
        self.assertEqual(status, 201)
        self.token = data['token']

    def serve(self, server):
        worker = threading.Thread(target=lambda: server.serve_forever(0.01), daemon=True)
        worker.start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return server

    def http(self, path, body=None, token=None, method=None, prefixed=True):
        conn = http.client.HTTPConnection('127.0.0.1', self.server.server_port, timeout=8)
        headers = {} if token is None else {'Authorization': f'Bearer {token}'}
        if body is not None:
            headers['Content-Type'] = 'application/json'
        try:
            conn.request(method or ('POST' if body is not None else 'GET'), (PREFIX if prefixed else '') + path,
                         (body if isinstance(body, bytes) else json.dumps(body)) if body is not None else None,
                         headers)
            result = conn.getresponse()
            self.assertEqual(result.getheader('Cache-Control'), 'no-store')
            return result.status, json.loads(result.read())
        finally:
            conn.close()

    def tune(self, index, *, token=None, **telemetry):
        return self.http('/ai/tune', {'requestId': f'request-{index}', 'preference': 'balanced', 'telemetry': telemetry},
                         self.token if token is None else token)

    def contextual_tune(self, context, telemetry, index=1, **extra):
        return self.http('/ai/tune', {'requestId': f'request-{index}', 'preference': 'balanced',
                                     'telemetry': telemetry, 'context': context, **extra}, self.token)

    def test_tuning_goal_private_normalized_and_replayable(self):
        context = self.app_context()
        telemetry = {'cpuLoadPct': 23.5}
        normalized = '优先减少滑动卡顿。\n仅在持续负载时提高响应。\n尽量省电。'
        goal = '\u3000\r\n优先减少滑动卡顿。\r\n仅在持续负载时提高响应。\r尽量省电。\n\u00a0'
        self.model.changes = {'APP_CPU_BIG_PCT': 70}
        code, result = self.contextual_tune(context, telemetry, goal=goal)
        self.assertEqual((code, result.get('quota', {}).get('used')), (200, 1), result)
        self.assertEqual(result['recommendation']['target'], context['app']['package'])
        request = self.model.calls[0][2]
        system, user = request['messages']
        self.assertEqual((system['role'], user['role']), ('system', 'user'))
        self.assertIn('优先减少滑动卡顿。', user['content'])
        self.assertEqual(json.loads(user['content'])['goal'], normalized)
        self.assertNotIn('优先减少滑动卡顿。', system['content'])
        for private in (context['app']['package'], 'request-1', self.token, 'Alice', 'alice',
                        self.credentials['password']):
            self.assertNotIn(private, json.dumps(request, ensure_ascii=False))
        self.app.store = Store(self.path, lambda: self.now)
        self.assertEqual(self.contextual_tune(context, telemetry, goal=normalized), (200, result))
        for changed in ({'goal': normalized + '更冷。'}, {}):
            code, data = self.contextual_tune(context, telemetry, **changed)
            self.assertEqual((code, data['error']['code']), (409, 'REQUEST_ID_CONFLICT'))
        self.assertEqual((len(self.model.calls), self.debit()), (1, 150))
        with sqlite3.connect(self.path) as db:
            self.assertNotIn('优先减少滑动卡顿。', '\n'.join(db.iterdump()))

    def test_invalid_tuning_goal_does_not_admit_attempt(self):
        context = self.app_context()
        for goal in (None, 17, False, [], {}, '', ' \n\u3000', 'a' * 161, '😀' * 120 + 'a',
                     '\x00降温', '\t降温', '降\x7f温', '降\u0085温', '降\u202e温', '\ufeff降温', '\ud800', '\udfff'):
            with self.subTest(goal=goal):
                code, data = self.contextual_tune(context, {'cpuLoadPct': 8}, goal=goal)
                self.assertEqual((code, data.get('error', {}).get('code')), (400, 'INVALID_TUNING_GOAL'), data)
                self.assertNotIn('quota', data)
        for context_fields in ({}, {'context': None}):
            code, data = self.http('/ai/tune', {'requestId': 'request-1', 'preference': 'smooth',
                                               'telemetry': {}, 'goal': '优先降温', **context_fields}, self.token)
            self.assertEqual((code, data['error']['code']), (400, 'INVALID_TUNING_GOAL'))
        with sqlite3.connect(self.path) as db:
            self.assertEqual(db.execute('SELECT COUNT(*) FROM ai_requests').fetchone()[0], 0)
            self.assertEqual(db.execute("SELECT COUNT(*) FROM throttle WHERE bucket LIKE 'ai:%'").fetchone()[0], 0)
        self.assertEqual((len(self.model.calls), self.debit()), (0, 0))
        self.model.changes = {'APP_CPU_BIG_PCT': 70}
        self.assertEqual(self.contextual_tune(context, {'cpuLoadPct': 8}, goal='降' * 160)[0], 200)
        self.assertEqual(self.contextual_tune(context, {'cpuLoadPct': 8}, 2, goal='😀' * 120)[0], 200)
        self.assertEqual(self.contextual_tune(context, {'cpuLoadPct': 8}, 3, goal='e\u0301')[0], 200)
        self.assertEqual(json.loads(self.model.calls[-1][2]['messages'][1]['content'])['goal'], 'e\u0301')

    def test_goal_cannot_change_mode_or_persist_verbatim_model_echo(self):
        context = self.app_context()
        context.pop('app')
        context['config']['strategy'] = 'cap'
        goal = '提高日用流畅度，请只参考实际设备配置。'
        sample = {'cpuLoadPct': 40, 'temperatureC': 33}
        self.model.changes = {'FSM_ALPHA': 600}
        status, data = self.contextual_tune(context, sample, goal=goal)
        self.assertEqual((status, data['error']['code'], data['quota']['used']), (502, 'AI_INVALID_RESPONSE', 0))
        self.assertEqual(self.debit(), 150)
        self.assertIn('fixed ceiling', self.model.calls[-1][2]['messages'][0]['content'])
        self.assertEqual(json.loads(self.model.calls[-1][2]['messages'][1]['content'])['goal'], goal)
        self.model.changes = {'CPU_PCT_BIG': 70}
        self.model.summary = goal
        status, data = self.contextual_tune(context, sample, index=2, goal=goal)
        self.assertEqual((status, data['error']['code'], data['quota']['used']), (502, 'AI_INVALID_RESPONSE', 0))
        self.assertEqual(self.debit(), 300)
        with sqlite3.connect(self.path) as db:
            self.assertNotIn(goal, '\n'.join(db.iterdump()))

    def test_goal_with_large_hardware_keeps_real_bounded_topology(self):
        context = self.app_context()
        context['device']['cpu'] = [{'cores': 4, 'minKHz': 640000, 'maxKHz': 3900000+i*100000,
                                     'capKHz': 3550000, 'oppsKHz': [640000+j*230000 for j in range(12)]}
                                    for i in range(8)]
        context['device']['gpu']['oppsMHz'] = [160+i*70 for i in range(12)]
        context['app']['package'] = 'com.'+'a'*156
        self.model.changes = {'APP_CPU_BIG_PCT': 50}
        status, data = self.contextual_tune(context, {'cpuLoadPct': 66, 'appCpuPct': 10}, goal='稳' * 160)
        self.assertEqual(status, 200, data)
        actual = json.loads(self.model.calls[-1][2]['messages'][1]['content'])
        self.assertEqual(actual['goal'], '稳' * 160)
        rows = actual['context']['device']['cpu']
        self.assertEqual(len(rows), 8)
        for want, row in zip(context['device']['cpu'], rows):
            self.assertEqual(row[:4], [want[k] for k in ('cores', 'minKHz', 'maxKHz', 'capKHz')])
            self.assertTrue(set(row[4] or []) <= set(want['oppsKHz']))
        self.assertEqual(data['recommendation']['target'], context['app']['package'])

    @staticmethod
    def app_context():
        return {
            'device': {'model': 'Example Phone', 'soc': 'SM8850', 'androidSdk': 36, 'ramMiB': 8192,
                       'cpu': [{'cores': 2, 'minKHz': 600000, 'maxKHz': 3600000, 'capKHz': 3000000},
                               {'cores': 6, 'minKHz': 400000, 'maxKHz': 2400000}],
                       'gpu': {'kind': 'kgsl', 'maxMHz': 1000, 'capMHz': 800}},
            'config': {'strategy': 'smart', 'cpuBigPct': 85, 'cpuLittlePct': 84, 'gpuPct': 90, 'fsmBounds': True},
            'app': {'package': 'com.example.Selected', 'category': 'video', 'manualMode': 'custom',
                    'current': {'APP_CPU_BIG_PCT': 0, 'APP_CPU_OTHER_PCT': 0, 'APP_GPU_PCT': 0}},
        }

    def test_context_app_target_is_bound_to_request_not_upstream(self):
        context = self.app_context()
        telemetry = {'cpuLoadPct': 23.5, 'appCpuPct': 8.5, 'gpuLoadPct': 17,
                     'temperatureC': 35, 'current': {'FSM_TICK_S': 2}}
        self.model.changes = {'APP_CPU_BIG_PCT': 70, 'APP_CPU_OTHER_PCT': 80, 'APP_GPU_PCT': 65}
        code, result = self.contextual_tune(context, telemetry)
        self.assertEqual(code, 200)
        rec = {'summary': '降低调度频率。', 'changes': self.model.changes,
               'scope': 'app', 'strategy': 'smart', 'target': 'com.example.Selected'}
        self.assertEqual(result['recommendation'], rec)
        self.assertEqual(result['quota']['used'], 1)
        self.assertEqual(self.debit(), 150)
        payload = self.model.calls[-1][2]
        instructions, data = (m['content'] for m in payload['messages'])
        sent = json.loads(data)
        self.assertEqual(sent['telemetry'], telemetry)
        self.assertEqual(sent['context']['app'], {k: v for k, v in context['app'].items() if k != 'package'})
        self.assertEqual(sent['context']['config'], context['config'])
        self.assertIn('3000000', data)
        self.assertIn('main process', instructions)
        for private in (context['app']['package'], 'request-1', self.token, self.credentials['username']):
            self.assertNotIn(private, data)
        self.app.store = Store(self.path, lambda: self.now)
        self.assertEqual(self.contextual_tune(context, telemetry), (200, result))
        self.assertEqual((len(self.model.calls), self.debit()), (1, 150))

    def test_context_invalid_pre_reservation_and_digest(self):
        context = self.app_context()
        for patch_app, sample, expected in (
            ({'category': 'game'}, {'cpuLoadPct': 5}, 'APP_TUNING_PROTECTED'),
            ({}, {'appCpuPct': 5}, 'APP_SAMPLE_REQUIRED'),
            ({}, {'cpuLoadPct': 5, 'appCpuPct': True}, 'INVALID_TUNE_REQUEST'),
            ({'manualCpuBigPct': 70}, {'cpuLoadPct': 5}, 'INVALID_TUNE_REQUEST'),
            ({'package': 'com.example:remote'}, {'cpuLoadPct': 5}, 'INVALID_TUNE_REQUEST'),
        ):
            with self.subTest(patch_app=patch_app, sample=sample):
                value = dict(context, app=dict(context['app'], **patch_app))
                code, data = self.contextual_tune(value, sample)
                self.assertEqual((code, data['error']['code']), (400, expected))
        for device in ({'model': 'https://example.test'}, {'gpu': {'kind': 'mali'}},
                       {'soc': 'Example', 'installId': 'fingerprint'},
                       {'cpu': [{'cores': 1, 'minKHz': 1, 'maxKHz': 7, 'oppsKHz': [4, 4]}]}):
            self.assertEqual(self.contextual_tune(dict(context, device=device), {'cpuLoadPct': 5})[0], 400)
        self.assertEqual(self.tune(1, appCpuPct=5)[0], 400)
        self.assertEqual((self.debit(), len(self.model.calls)), (0, 0))
        with sqlite3.connect(self.path) as db:
            self.assertEqual(db.execute('SELECT COUNT(*) FROM ai_requests').fetchone()[0], 0)
        self.model.changes = {'APP_CPU_BIG_PCT': 60}
        self.assertEqual(self.contextual_tune(context, {'cpuLoadPct': 5})[0], 200)
        for changed in (dict(context, app=dict(context['app'], package='com.example.Other')),
                        dict(context, config=dict(context['config'], strategy='cap')),
                        dict(context, device=dict(context['device'], model='Other Phone'))):
            code, data = self.contextual_tune(changed, {'cpuLoadPct': 5})
            self.assertEqual((code, data['error']['code']), (409, 'REQUEST_ID_CONFLICT'))
        self.assertEqual((self.debit(), len(self.model.calls)), (150, 1))

    def test_context_mode_specific_device_and_app_whitelists(self):
        context = self.app_context()
        del context['app']
        cap = dict(context, config=dict(context['config'], strategy='cap'))
        self.assertEqual(self.contextual_tune(cap, {'current': {'FSM_TICK_S': 2}})[0], 400)
        self.assertEqual(self.contextual_tune(cap, {})[1]['error']['code'], 'AI_INVALID_RESPONSE')
        self.model.changes = {'CPU_PCT_BIG': 70}
        self.assertEqual(self.contextual_tune(context, {}, 2)[1]['error']['code'], 'AI_INVALID_RESPONSE')
        prompts = [call[2]['messages'][0]['content'] for call in self.model.calls]
        self.assertNotEqual(*prompts)
        self.assertIn('fixed ceiling', prompts[0])
        self.assertIn('adaptive FSM', prompts[1])
        for changes in ({'CPU_PCT_MID': 65}, {'CPU_PCT_MID2': 65}, {'CPU_PCT_BIG': 85}):
            self.model.changes = changes
            self.assertEqual(self.contextual_tune(cap, {})[1]['error']['code'], 'AI_INVALID_RESPONSE')
        self.model.changes = {'CPU_PCT_BIG': 65, 'CPU_PCT_LITTLE': 80, 'GPU_PCT': 75}
        code, data = self.contextual_tune(cap, {})
        self.assertEqual((code, data['recommendation']),
                         (200, {'summary': '降低调度频率。', 'changes': self.model.changes,
                                'scope': 'device', 'strategy': 'cap'}))
        app = self.app_context()
        app['device'] = {'cpu': [app['device']['cpu'][0]] * 2, 'gpu': {'kind': 'kgsl', 'capMHz': 500}}
        app['config']['strategy'] = 'cap'
        sample = {'cpuLoadPct': 30}
        for changes in ({'APP_CPU_OTHER_PCT': 50}, {'APP_GPU_PCT': 65}, {'CPU_PCT_BIG': 55}):
            self.model.changes = changes
            self.assertEqual(self.contextual_tune(app, sample, 3)[1]['error']['code'], 'AI_INVALID_RESPONSE')
        self.model.changes = {'APP_CPU_BIG_PCT': 60}
        self.assertEqual(self.contextual_tune(app, sample, 3)[1]['recommendation']['strategy'], 'cap')
        self.assertIn('Cap: fixed global caps', self.model.calls[-1][2]['messages'][0]['content'])

    def debit(self, day=None):
        with sqlite3.connect(self.path) as db:
            row = db.execute('SELECT debited FROM ai_token_days WHERE day=?',
                             (day or calendar(self.now)[0],)).fetchone()
        return row[0] if row else 0

    def seed_debit(self, value):
        with sqlite3.connect(self.path) as db:
            db.execute('INSERT INTO ai_token_days VALUES (?,?)', (calendar(self.now)[0], value))

    def other_token(self, username):
        code, data = self.http('/auth/register', dict(self.credentials, username=username))
        self.assertEqual(code, 201)
        return data['token']

    def test_account_persistence_expiry_logout_throttle(self):
        self.app.store = Store(self.path, lambda: self.now)
        self.assertEqual(self.http('/auth/me', token=self.token)[1]['user'], {'username': 'alice'})
        self.assertEqual(self.http('/auth/register', self.credentials)[0], 409)
        code, logged_in = self.http('/auth/login', self.credentials)
        self.assertEqual(code, 200)
        self.assertNotEqual(logged_in['token'], self.token)
        with sqlite3.connect(self.path) as db:
            self.assertEqual(db.execute('SELECT length(salt),length(password_hash) FROM accounts').fetchone(), (16, 32))
            hashes = {x[0] for x in db.execute('SELECT token_hash FROM sessions')}
            self.assertEqual(hashes, {digest(logged_in['token']), digest(self.token)})
        self.assertEqual(self.http('/auth/logout', token=self.token, method='POST'), (200, {'ok': True}))
        self.assertEqual(self.http('/auth/me', token=self.token)[0], 401)
        self.assertEqual(self.http('/auth/me', token=logged_in['token'])[0], 200)
        for _ in range(7):
            self.assertEqual(self.http('/auth/login', dict(self.credentials, password='incorrect password'))[0], 401)
        self.assertEqual(self.http('/auth/login', self.credentials)[1]['error']['code'], 'AUTH_RATE_LIMITED')
        self.now += SESSION_S
        self.assertEqual(self.http('/auth/me', token=logged_in['token'])[0], 401)

    def test_model_wire_quota_and_replay_across_midnight(self):
        code, data = self.tune(1, cpuLoadPct=28.5, current={'FSM_TICK_S': 2})
        self.assertEqual(code, 200)
        self.assertEqual(data['quota'], dict(limit=3, used=1, remaining=2, day='2026-12-09', resetAt='2026-12-10T00:00:00+08:00'))
        path, auth, request = self.model.calls[0]
        self.assertEqual((path, auth, request['model']), ('/v1/chat/completions', 'Bearer synthetic-key', 'fake-test'))
        self.assertEqual(json.loads(request['messages'][1]['content']), {'preference': 'balanced', 'telemetry': {'cpuLoadPct': 28.5, 'current': {'FSM_TICK_S': 2}}})
        self.assertEqual(self.tune(1, cpuLoadPct=28.5, current={'FSM_TICK_S': 2}), (200, data))
        self.assertEqual(self.tune(1)[1]['error']['code'], 'REQUEST_ID_CONFLICT')
        self.assertEqual(request['max_tokens'], MAX_OUTPUT_TOKENS)
        self.assertEqual(len(self.model.calls), 1)
        self.assertEqual(self.debit(), 150)
        self.assertEqual(self.tune(2)[0], 200)
        self.assertEqual(self.tune(3)[0], 200)
        self.assertEqual(self.tune(4)[1]['error']['code'], 'QUOTA_EXHAUSTED')
        self.assertEqual(self.debit(), 450)
        self.now += 120
        self.assertEqual(self.tune(1, cpuLoadPct=28.5, current={'FSM_TICK_S': 2})[1]['quota']['used'], 0)
        self.assertEqual(self.debit(), 0)
        self.assertEqual(self.tune(4)[1]['quota']['used'], 1)
        self.assertEqual(self.debit(), 150)
        self.assertEqual(self.debit('2026-12-09'), 450)

    def test_upstream_and_validation_failure_release(self):
        self.assertEqual(self.tune(1, unsafe='anything')[0], 400)
        self.assertEqual(self.tune(1, current={'FSM_TICK_S': True})[0], 400)
        self.assertEqual(self.debit(), 0)
        self.model.code = 500
        self.assertEqual(self.tune(1)[1]['error']['code'], 'AI_UPSTREAM_FAILED')
        self.assertEqual(self.debit(), TOKEN_RESERVATION)
        self.model.code = 200
        for changes in ({'FSM_GPU_GAME': 10}, {'FSM_LEARN_RATE': 501}, {'FSM_ALPHA': True}, {'FSM_TICK_S': 3.0}):
            self.model.changes = changes
            code, data = self.tune(1)
            self.assertEqual((code, data['error']['code'], data['quota']['used']), (502, 'AI_INVALID_RESPONSE', 0))
        self.assertEqual(self.debit(), TOKEN_RESERVATION + 4 * 150)
        self.model.changes = {'FSM_ALPHA': 400, 'FSM_TICK_S': 2, 'FSM_LEARN_RATE': 100}
        self.assertEqual(self.tune(1)[1]['quota']['used'], 1)
        self.assertEqual(self.debit(), TOKEN_RESERVATION + 5 * 150)
        self.app.provider = None
        self.assertEqual(self.tune(1)[0], 200)
        self.assertEqual(self.tune(2)[1]['error']['code'], 'AI_UNAVAILABLE')

    def test_missing_and_malformed_usage_keep_full_debit(self):
        cases = [(False, None), (True, None), (True, {}), (True, {'total_tokens': True}),
                 (True, {'total_tokens': 150.0}), (True, {'total_tokens': '150'}),
                 (True, {'total_tokens': -1}), (True, {'total_tokens': 0}),
                 (True, {'total_tokens': TOKEN_RESERVATION + 1}), (True, {'total_tokens': 10**80})]
        for i, (include_usage, usage) in enumerate(cases, 1):
            with self.subTest(include_usage=include_usage, usage=usage):
                self.model.include_usage = include_usage
                self.model.usage = usage
                code, data = self.tune(1)  # Failed IDs can be retried, but each send is debited.
                self.assertEqual((code, data['error']['code'], data['quota']['used']),
                                 (502, 'AI_INVALID_RESPONSE', 0))
                self.assertEqual(self.debit(), i * TOKEN_RESERVATION)
        self.assertEqual(len(self.model.calls), len(cases))

    def test_no_send_busy_releases_both_budgets(self):
        with patch.object(self.app.provider.slots, 'acquire', return_value=False):
            code, data = self.tune(1)
        self.assertEqual((code, data['error']['code'], data['quota']['used']), (503, 'AI_BUSY', 0))
        self.assertEqual((self.debit(), len(self.model.calls)), (0, 0))
        self.assertEqual(self.tune(1)[0], 200)
        self.assertEqual(self.debit(), 150)

    def test_timeout_after_send_keeps_full_debit(self):
        self.model.gate.clear()
        try:
            with patch('ai.UPSTREAM_SECONDS', 0.75):
                code, data = self.tune(1)
            self.assertTrue(self.model.called.is_set())
            self.assertEqual((code, data['error']['code'], data['quota']['used']), (502, 'AI_UPSTREAM_FAILED', 0))
        finally:
            self.model.gate.set()
        self.app.store = Store(self.path, lambda: self.now)
        self.assertEqual(self.debit(), TOKEN_RESERVATION)
        self.assertEqual(self.tune(1)[0], 200)
        self.assertEqual(self.debit(), TOKEN_RESERVATION + 150)

    def test_multithreaded_reservation_duplicate_and_caps(self):
        self.model.gate.clear()
        self.addCleanup(self.model.gate.set)
        original = self.app.provider.suggest
        barrier = threading.Barrier(4)
        def waiting(payload):
            barrier.wait(timeout=5)
            return original(payload)
        self.app.provider.suggest = waiting
        with concurrent.futures.ThreadPoolExecutor(5) as pool:
            futures = [pool.submit(self.tune, i) for i in range(3)]
            barrier.wait(timeout=5)
            try:
                self.assertEqual(self.tune(0)[1]['error']['code'], 'REQUEST_IN_PROGRESS')
                self.assertEqual(self.tune(9)[1]['error']['code'], 'QUOTA_RESERVED')
            finally:
                self.model.gate.set()
            self.assertEqual(sorted(f.result()[1]['quota']['used'] for f in futures), [1, 2, 3])
        self.assertEqual(len(self.model.calls), 3)

    def test_global_concurrent_exact_cap_and_replay_after_restart(self):
        second = self.other_token('eve')
        self.seed_debit(AI_DAY_LIMIT - TOKEN_RESERVATION)
        self.model.usage['total_tokens'] = TOKEN_RESERVATION
        self.model.gate.clear()
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            first = pool.submit(self.tune, 1)
            try:
                self.assertTrue(self.model.called.wait(5))
                self.assertEqual(self.debit(), AI_DAY_LIMIT)
                code, data = pool.submit(self.tune, 1, token=second).result(5)
                self.assertEqual((code, data['error']['code'], data['quota']['used']), (429, 'AI_DAILY_BUDGET', 0))
                self.assertEqual(len(self.model.calls), 1)
            finally:
                self.model.gate.set()
            self.assertEqual(first.result()[0], 200)
        self.app.store = Store(self.path, lambda: self.now)
        self.assertEqual(self.tune(1)[0], 200)  # No spend even though the same day is full.
        self.assertEqual(self.tune(1, token=second)[1]['error']['code'], 'AI_DAILY_BUDGET')
        self.assertEqual(self.debit(), AI_DAY_LIMIT)
        self.assertEqual(len(self.model.calls), 1)
        self.now += 120
        self.assertEqual(self.tune(1, token=second)[0], 200)
        self.assertEqual(self.debit(), TOKEN_RESERVATION)

    def test_global_actual_settlement_reopens_admission(self):
        second = self.other_token('eve')
        self.seed_debit(AI_DAY_LIMIT - TOKEN_RESERVATION - 150)
        self.assertEqual(self.tune(1)[0], 200)
        self.assertEqual(self.debit(), AI_DAY_LIMIT - TOKEN_RESERVATION)
        self.assertEqual(self.tune(1, token=second)[0], 200)
        self.assertEqual(self.debit(), AI_DAY_LIMIT - TOKEN_RESERVATION + 150)
        self.assertEqual(len(self.model.calls), 2)
        self.assertEqual(self.tune(2)[1]['error']['code'], 'AI_DAILY_BUDGET')
        self.assertEqual(len(self.model.calls), 2)

    def test_stale_same_day_keeps_debit_and_never_refunds_replacement(self):
        self.now -= 600
        self.seed_debit(AI_DAY_LIMIT - 2 * TOKEN_RESERVATION)
        account, _ = self.store.authenticate(self.token)
        old, _, _ = self.store.reserve(account, 'same-day', bytes(32), TOKEN_RESERVATION)
        self.now += LEASE_S
        self.app.store = self.store = Store(self.path, lambda: self.now)
        self.assertEqual(self.debit(), AI_DAY_LIMIT - TOKEN_RESERVATION)
        replacement, _, _ = self.store.reserve(account, 'same-day', bytes(32), TOKEN_RESERVATION)
        self.assertEqual(self.debit(), AI_DAY_LIMIT)
        self.store.release(account, 'same-day', old, 0)
        self.assertEqual(self.debit(), AI_DAY_LIMIT)
        self.store.release(account, 'same-day', replacement, 100)
        self.assertEqual(self.debit(), AI_DAY_LIMIT - TOKEN_RESERVATION + 100)
        self.assertEqual(self.store.current_quota(account)['used'], 0)

    def test_legacy_requests_migrate_without_changing_replay(self):
        # Represent the pre-upgrade request table exactly, with an old successful result.
        with sqlite3.connect(self.path) as db:
            db.execute('ALTER TABLE ai_requests DROP COLUMN token_hold')
            db.execute('DROP TABLE ai_token_days')
            account, _ = self.store.authenticate(self.token)
            result = '{"summary":"旧的历史建议。","changes":{"FSM_TICK_S":3}}'
            from ai import tune_input
            request_id, _, fp = tune_input({'requestId': 'request-1', 'preference': 'balanced', 'telemetry': {}})
            db.execute('INSERT INTO ai_requests VALUES (?,?,?,?,NULL,0,?)',
                       (account, request_id, fp, calendar(self.now)[0], result))
        self.app.store = Store(self.path, lambda: self.now)
        self.app.store = Store(self.path, lambda: self.now)  # Migration is idempotent.
        code, data = self.tune(1)
        self.assertEqual((code, data['quota']['used'], data['recommendation']), (200, 1, json.loads(result)))
        self.assertEqual((self.debit(), len(self.model.calls)), (0, 0))
        self.assertEqual(self.tune(2)[0], 200)
        self.assertEqual(self.debit(), 150)

    def test_protocol_limits_and_trusted_peer(self):
        def post(body, headers):
            with_raw = http.client.HTTPConnection('127.0.0.1', self.server.server_port, timeout=5)
            try:
                with_raw.request('POST', PREFIX + '/auth/login', body, headers)
                result = with_raw.getresponse()
                return result.status, json.loads(result.read())['error']['code']
            finally:
                with_raw.close()
        json_header = {'Content-Type': 'application/json'}
        self.assertEqual(post(' ' * 4097, json_header), (413, 'BODY_TOO_LARGE'))
        self.assertEqual(post(b'\xff', json_header), (400, 'INVALID_JSON'))
        self.assertEqual(post('{"username":"alice","username":"bob"}', json_header), (400, 'INVALID_JSON'))
        self.assertEqual(post('{}', {}), (415, 'JSON_REQUIRED'))
        self.assertEqual(post('null', json_header), (400, 'INVALID_CREDENTIAL_FORMAT'))
        self.assertEqual(post('{}', dict(json_header, **{'Transfer-Encoding': 'chunked'})), (400, 'UNSUPPORTED_ENCODING'))
        self.app.trust_proxy = True
        self.assertEqual(post('{}', json_header), (400, 'INVALID_CLIENT_IP'))
        self.assertEqual(post('{}', dict(json_header, **{'X-Real-IP': '127.0.0.1, 1.2.3.4'})), (400, 'INVALID_CLIENT_IP'))
        self.assertEqual(post('{}', dict(json_header, **{'X-Real-IP': '192.0.2.5'})), (400, 'INVALID_CREDENTIAL_FORMAT'))

    def test_accounts_have_separate_slots_and_idempotency(self):
        self.assertEqual(self.tune(1)[1]['quota']['used'], 1)
        first = self.token
        code, other = self.http('/auth/register', dict(self.credentials, username='eve'))
        self.assertEqual(code, 201)
        self.token = other['token']
        self.assertEqual(self.tune(1)[1]['quota']['used'], 1)
        self.assertEqual(len(self.model.calls), 2)
        self.assertEqual(self.http('/auth/me', token=first)[1]['quota']['used'], 1)

    def test_stale_reservation_midnight_and_public_health(self):
        self.assertEqual(self.http('/health', prefixed=False), (200, {'ok': True}))
        self.assertEqual(self.http('/auth/me', prefixed=False)[0], 404)
        a, _ = self.store.authenticate(self.token)
        lease, _, _ = self.store.reserve(a, 'dead-req', bytes(32), TOKEN_RESERVATION)
        self.now += LEASE_S
        new, _, _ = self.store.reserve(a, 'dead-req', bytes(32), TOKEN_RESERVATION)
        self.assertNotEqual(lease, new)
        self.store.release(a, 'dead-req', lease, 0)
        self.assertEqual(self.store.finish(a, 'dead-req', new, '{}', 100)['used'], 1)
        self.assertEqual(self.debit('2026-12-09'), TOKEN_RESERVATION)
        self.assertEqual(self.debit(), 100)
        self.now += 86399  # One second before the following midnight.
        later, _, before = self.store.reserve(a, 'next-day', bytes(32), TOKEN_RESERVATION)
        self.assertEqual(before['day'], '2026-12-10')
        self.now += 1
        after = self.store.finish(a, 'next-day', later, '{}', 125)
        self.assertEqual((after['day'], after['used']), ('2026-12-11', 1))
        self.assertEqual(self.debit('2026-12-10'), 225)
        self.assertEqual(self.debit(), 0)


if __name__ == '__main__':
    unittest.main()
