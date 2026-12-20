import concurrent.futures
import http.client
import json
import sqlite3
from contextlib import closing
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
        text = getattr(self.server, 'raw_content', json.dumps(content))
        answer = {'choices': [{'finish_reason': 'stop', 'message': {'content': text}}]}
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
        with closing(sqlite3.connect(self.path)) as db, db:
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
        with closing(sqlite3.connect(self.path)) as db, db:
            self.assertEqual(db.execute('SELECT COUNT(*) FROM ai_requests').fetchone()[0], 0)
            self.assertEqual(db.execute("SELECT COUNT(*) FROM throttle WHERE bucket LIKE 'ai:%'").fetchone()[0], 0)
        self.assertEqual((len(self.model.calls), self.debit()), (0, 0))
        self.model.changes = {'APP_CPU_BIG_PCT': 70}
        self.assertEqual(self.contextual_tune(context, {'cpuLoadPct': 8}, goal='降' * 160)[0], 200)
        self.assertEqual(self.contextual_tune(context, {'cpuLoadPct': 8}, 2, goal='😀' * 120)[0], 200)
        self.assertEqual(self.contextual_tune(context, {'cpuLoadPct': 8}, 3, goal='e\u0301')[0], 200)
        self.assertEqual(json.loads(self.model.calls[-1][2]['messages'][1]['content'])['goal'], 'e\u0301')

    def test_guest_smart_quota_replay_and_privacy(self):
        install = {'installation': 'ab' * 16}
        context = self.app_context()
        context.pop('app')
        current = {'FSM_BATTERY_BIAS': 0, 'FSM_LEARN_PROGRESS': -1, 'FSM_LEARN_RATE': 80}
        request = dict(install, preference='battery', context=context, telemetry={'current': current}, requestId='guest-000')
        self.model.changes = {'FSM_BATTERY_BIAS': 100}
        self.assertEqual(self.http('/ai/guest/quota', install)[1]['quota']['remaining'], 3)
        self.assertEqual(self.http('/ai/guest/tune', dict(request, installation='0'*32))[0], 400)
        self.assertEqual(self.http('/ai/guest/tune', dict(request, telemetry={}))[0], 400)
        self.assertEqual(self.http('/ai/guest/tune', dict(request, context=self.app_context()))[0], 400)
        for i in range(3):
            request['requestId'] = 'guest-00' + str(i)
            status, result = self.http('/ai/guest/tune', request)
            self.assertEqual((status, result['quota']['remaining']), (200, 2-i))
            self.assertEqual(self.http('/ai/guest/tune', request), (status, result))
        self.assertEqual(len(self.model.calls), 3)
        self.assertNotIn(install['installation'], str(self.model.calls))
        self.assertEqual(self.http('/ai/guest/tune', dict(request, requestId='guest-004'))[0], 429)
        self.assertEqual(self.http('/ai/guest/quota', install)[1]['quota']['remaining'], 0)
        self.now += 180
        self.assertEqual(self.http('/ai/guest/quota', install)[1]['quota']['remaining'], 3)

    def test_guest_fixed_and_app_share_installation_quota(self):
        context = self.app_context()
        context['config']['strategy'] = 'cap'
        app = context.pop('app')
        install = {'installation': 'fe'*16}
        request = dict(install, preference='balanced', context=context, telemetry={'cpuLoadPct': 25}, requestId='fixed-000')
        send = lambda: self.http('/ai/guest/tune', request)
        self.assertEqual(self.http('/ai/guest/tune', {k:v for k,v in request.items() if k!='context'})[0], 400)
        self.model.changes = {'CPU_PCT_BIG': 65}
        code, data = send()
        self.assertEqual((code, data['recommendation']['scope'], data['quota']['remaining']), (200, 'device', 2))
        self.assertEqual(send(), (code, data))
        context['app'] = app
        request['requestId'] = 'application-001'
        self.assertEqual(send()[0], 502)  # 整机参数不得用于应用
        self.model.changes = {'APP_CPU_BIG_PCT': 60}
        for i, mode in enumerate(('cap', 'smart')):
            request['requestId'] = 'application-00'+str(i+2)
            context['config']['strategy'] = mode
            code, data = send()
            self.assertEqual((code, data['recommendation']['target'], data['quota']['remaining']), (200, app['package'], 1-i))
        request['requestId'] = 'application-004'
        self.assertEqual(send()[0], 429)
        self.assertEqual(self.http('/ai/guest/quota', install)[1]['quota']['remaining'], 0)
        self.assertNotIn(install['installation'], str(self.model.calls))
        self.assertNotIn(app['package'], str(self.model.calls))

    def test_smart_preferences_are_separate_from_manual_alpha(self):
        context = self.app_context()
        context.pop('app')
        current = {'FSM_BATTERY_BIAS': 150, 'FSM_LEARN_PROGRESS': -1, 'FSM_LEARN_RATE': 80}
        sample = {'cpuLoadPct': 26, 'current': current}
        for i, invalid in enumerate(({'FSM_ALPHA': 200}, {'FSM_BATTERY_BIAS': 651}, {'FSM_LEARN_PROGRESS': -2})):
            self.model.changes = invalid
            code, data = self.contextual_tune(context, sample, index=i + 1)
            self.assertEqual((code, data['quota']['used']), (502, 0))
        self.model.changes = {'FSM_BATTERY_BIAS': 650, 'FSM_LEARN_PROGRESS': 200, 'FSM_LEARN_RATE': 0}
        code, data = self.contextual_tune(context, sample, index=4)
        self.assertEqual(code, 200)
        self.assertEqual(data['recommendation']['changes'], self.model.changes)

    def test_guest_normalizes_display_only_and_replays_one_charge(self):
        context = self.app_context()
        del context['app']
        current = {'FSM_BATTERY_BIAS': 0, 'FSM_LEARN_PROGRESS': -1, 'FSM_LEARN_RATE': 80}
        request = dict(installation='cd'*16, context=context, preference='battery', requestId='guest-format',
                       telemetry={'current': current}, goal='轻载时小幅节能。')
        self.model.raw_content = '```json\n' + json.dumps({
            'summary': '  温度 36℃，\n偏向 0 → 100。 ',
            'changes': dict(current, FSM_BATTERY_BIAS='100')}) + '\n```'
        result = self.http('/ai/guest/tune', request)
        self.assertEqual(result[0], 200, result)
        self.assertEqual(result[1]['recommendation']['changes'], {'FSM_BATTERY_BIAS': 100})
        self.assertEqual(result[1]['quota']['used'], 1)
        self.assertEqual(self.http('/ai/guest/tune', request), result)
        self.assertEqual((len(self.model.calls), self.debit()), (1, 150))
        self.assertIn('"FSM_BATTERY_BIAS":[0,0,500]', self.model.calls[0][2]['messages'][0]['content'])

    def test_normalization_does_not_bypass_boundaries(self):
        context = self.app_context()
        context['app']['current']['APP_CPU_BIG_PCT'] = 65
        for raw in ('{"summary":"正常。","changes":{"APP_CPU_BIG_PCT":"66"}}',
                    '{"summary":"正常。","changes":{"APP_CPU_BIG_PCT":61,"APP_CPU_BIG_PCT":60}}',
                    '{"summary":"正常。","changes":{"APP_CPU_BIG_PCT":60,"GPU_PCT":30}}',
                    '{"summary":"正常。","changes":{"APP_CPU_BIG_PCT":"60%"}}',
                    '{"summary":"正常。","changes":{"APP_CPU_BIG_PCT":65}}',
                    '{"summary":"<script>","changes":{"APP_CPU_BIG_PCT":60}}'):
            self.model.raw_content = raw
            code, data = self.contextual_tune(context, {'cpuLoadPct': 30})
            self.assertEqual((code, data['error']['code'], data['quota']['used']), (502, 'AI_INVALID_RESPONSE', 0))
        self.assertIn('"APP_CPU_BIG_PCT":[65,35,64]', self.model.calls[0][2]['messages'][0]['content'])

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
        with closing(sqlite3.connect(self.path)) as db, db:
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

    def strategy_request(self, kind='state', target='moderate', current=None, mode='smart', **extra):
        context = self.app_context()
        del context['app']
        context['config']['strategy'] = mode
        if kind == 'profile':
            context['config']['profile'] = target
        if current is None:
            current = {'little': 60, 'big': 70, 'gpu': 0}
        request = dict(requestId='kin-test-001', preference='balanced', telemetry={'cpuLoadPct': 12.5},
                       context=context, strategy=dict(version=3, kind=kind, target=target, current=current))
        return dict(request, **extra)

    def strategy_reply(self, steps, summary='建议保持当前上限。', **extra):
        result = dict(summary=summary, steps=steps, **extra)
        self.model.raw_content = json.dumps(result)
        return result

    def test_v3_bearer_direction_only_and_private_prompt(self):
        request = self.strategy_request(goal='保持日用流畅，降低功耗。')
        expected = self.strategy_reply({'big': 1, 'little': -1, 'gpu': 0})
        status, data = self.http('/ai/tune', request, self.token)
        self.assertEqual((status, data.get('recommendation')), (200, expected), data)
        self.assertEqual(data['quota']['used'], 1)
        system, user = self.model.calls[0][2]['messages']
        wire = json.loads(user['content'])
        self.assertEqual(wire['strategy'], request['strategy'])
        self.assertEqual(wire['goal'], request['goal'])
        self.assertIn('steps', system['content'])
        self.assertNotIn('changes', system['content'])
        self.assertNotIn(request['goal'], system['content'])
        for private in (self.token, request['requestId'], self.credentials['username']):
            self.assertNotIn(private, str(self.model.calls))

    def test_v3_guest_category_does_not_require_learning_parameters(self):
        request = self.strategy_request('category', 'reading', {'gpu': 0}, installation='ab' * 16)
        expected = self.strategy_reply({'gpu': 0})
        status, data = self.http('/ai/guest/tune', request)
        self.assertEqual((status, data.get('recommendation')), (200, expected), data)
        self.assertEqual(data['quota']['remaining'], 2)
        self.assertEqual(json.loads(self.model.calls[0][2]['messages'][1]['content'])['strategy']['target'], 'reading')
        self.assertNotIn(request['installation'], str(self.model.calls))

    def reject_strategy(self, request):
        with patch.object(self.store, 'reserve', wraps=self.store.reserve) as reserve:
            status, data = self.http('/ai/tune', request, self.token)
            self.assertEqual((status, data.get('error', {}).get('code')), (400, 'INVALID_TUNE_REQUEST'), data)
            self.assertNotIn('quota', data)
            reserve.assert_not_called()
        self.assertEqual((self.debit(), len(self.model.calls)), (0, 0))

    def test_v3_all_non_game_targets_and_modes(self):
        from ai import tune_input
        for kind, targets in (
            ('state', ('deep_idle', 'light_idle', 'moderate', 'heavy', 'sustained')),
            ('category', ('video', 'social', 'reading', 'news', 'audio')),
            ('profile', ('balance', 'performance', 'powersave', 'fast', 'video', 'social', 'reading', 'music')),
        ):
            for target in targets:
                for mode in (('smart', 'cap') if kind == 'profile' else ('smart',)):
                    with self.subTest(kind=kind, target=target, mode=mode):
                        current = {'big': 3600000} if kind == 'profile' else {'little': 10, 'big': 100, 'gpu': 0}
                        request = self.strategy_request(kind, target, current, mode)
                        _, payload, _ = tune_input(request)
                        self.assertEqual(payload['strategy'], request['strategy'])
                        self.assertEqual(payload['context'], request['context'])

    def test_v3_requires_a_closed_strategy_object(self):
        request = self.strategy_request()
        strategy = request['strategy']
        for bad in (None, True, 3, 'state', [], {}, dict(strategy, path='cpu'), dict(strategy, answers={})):
            with self.subTest(bad=bad):
                self.reject_strategy(dict(request, strategy=bad))
        for key in strategy:
            with self.subTest(missing=key):
                self.reject_strategy(dict(request, strategy={k: v for k, v in strategy.items() if k != key}))

    def test_v3_only_accepts_integer_version_three(self):
        request = self.strategy_request()
        for version in (1, 2, 4, 3.0, '3', True, None, []):
            with self.subTest(version=version):
                self.reject_strategy(dict(request, strategy=dict(request['strategy'], version=version)))

    def test_v3_rejects_unknown_and_cross_kind_targets(self):
        for kind, target in (('state', 'gaming'), ('state', 'video'), ('state', 'HEAVY'), ('state', ['heavy']),
                             ('category', 'game'), ('category', 'music'), ('category', 'tool'), ('category', None),
                             ('profile', 'news'), ('profile', 'audio'), ('profile', 'balanced'), ('profile', {}),
                             ('profile', 'game'), ('app', 'reading'), ('', ''), (None, 'video'), ([], 'video')):
            with self.subTest(kind=kind, target=target):
                current = {'gpu': 700} if kind == 'profile' else {'gpu': 80}
                self.reject_strategy(self.strategy_request(kind, target, current))

    def test_v3_requires_separate_context_not_an_app_or_answers(self):
        request = self.strategy_request()
        for bad in (dict(request, context=None), dict(request, context={}), dict(request, context=self.app_context()),
                    dict(request, answers={}), dict(request, answers=None), dict(request, answers={'heat': 'low'}),
                    dict(request, context=dict(request['context'], strategy=request['strategy'])),
                    {k: v for k, v in request.items() if k != 'context'}):
            with self.subTest(keys=list(bad)):
                self.reject_strategy(bad)

    def test_removed_frame_probe_rejected_before_quota(self):
        for reply in (self.tune('legacy', frameSubmitHz=90),
                      self.contextual_tune(self.app_context(), {'cpuLoadPct': 30, 'frameSubmitHz': 60})):
            self.assertEqual(reply[0], 400)
        self.assertEqual(len(self.model.calls), 0)

    def test_v3_telemetry_only_allows_device_load_heat_and_battery(self):
        request = self.strategy_request()
        for sample in ({'current': {}}, {'current': {'FSM_ALPHA': 450}}, {'appCpuPct': 20}, {'frameSubmitHz': 90},
                       {'batteryPct': False}, {'temperatureC': 126}, {'gpuLoadPct': -1}, {'cpuLoadPct': 100.1}):
            with self.subTest(sample=sample):
                self.reject_strategy(dict(request, telemetry=sample))
        request['telemetry'] = {'cpuLoadPct': 0, 'gpuLoadPct': 100, 'temperatureC': -10, 'batteryPct': 50.5}
        self.strategy_reply({'little': 0, 'big': 0, 'gpu': 0})
        self.assertEqual(self.http('/ai/tune', request, self.token)[0], 200)
        self.assertEqual(json.loads(self.model.calls[0][2]['messages'][1]['content'])['telemetry'], request['telemetry'])

    def test_v3_current_requires_a_nonempty_axes_subset_of_integers(self):
        request = self.strategy_request()
        for current in (None, [], {}, {'mid': 60}, {'big': 60, 'little': 30, 'gpu': 20, 'other': 45},
                        {'GPU': 50}, {'gpu': True}, {'gpu': 0.0}, {'little': '50'}, {'big': [70]}):
            with self.subTest(current=current):
                self.reject_strategy(dict(request, strategy=dict(request['strategy'], current=current)))

    def test_v3_state_category_percent_limits(self):
        from ai import tune_input
        for kind, target in (('state', 'sustained'), ('category', 'news')):
            for axis, lo in (('little', 10), ('big', 10), ('gpu', 0)):
                with self.subTest(kind=kind, axis=axis):
                    for value in (lo - 1, 101):
                        self.reject_strategy(self.strategy_request(kind, target, {axis: value}))
                    for value in (lo, 100):
                        request = self.strategy_request(kind, target, {axis: value})
                        self.assertEqual(tune_input(request)[1]['strategy']['current'], {axis: value})

    def test_v3_state_category_require_smart_mode(self):
        for kind, target in (('state', 'deep_idle'), ('category', 'audio')):
            self.reject_strategy(self.strategy_request(kind, target, mode='cap'))

    def test_v3_profile_requires_exact_config_proof(self):
        request = self.strategy_request('profile', 'video', {'gpu': 800})
        config = request['context']['config']
        del config['profile']
        config['appProfile'] = True
        self.reject_strategy(request)
        for bad in ('social', 'Video', False, ['video'], {}, None):
            with self.subTest(bad=bad):
                config['profile'] = bad
                self.reject_strategy(request)

    def test_v3_profile_proof_not_accepted_for_state_or_v2(self):
        request = self.strategy_request()
        request['context']['config']['profile'] = 'performance'
        self.reject_strategy(request)
        del request['strategy']
        self.reject_strategy(request)

    def test_v3_profile_ranges_cannot_be_widened_by_device_limits(self):
        from ai import tune_input
        for key, low, high in (('big', 100000, 8000000), ('little', 100000, 2400000), ('gpu', 1, 4000)):
            request = self.strategy_request('profile', 'fast', {key: low})
            device = request['context']['device']
            device['cpu'][0]['maxKHz'] = 8000000
            device['gpu']['maxMHz'] = 5000
            for value in (low, high):
                request['strategy']['current'][key] = value
                self.assertEqual(tune_input(request)[1]['strategy']['current'], {key: value})
            for value in (low - 1, high + 1, str(low), float(low), True):
                with self.subTest(axis=key, value=value):
                    request['strategy']['current'][key] = value
                    self.reject_strategy(request)

    def test_v3_profile_needs_matching_hardware_peaks_per_axis(self):
        for axis, excess in (('little', 2400001), ('big', 3600001), ('gpu', 1001)):
            with self.subTest(axis=axis):
                self.reject_strategy(self.strategy_request('profile', 'reading', {axis: excess}))
                request = self.strategy_request('profile', 'reading', {axis: excess - 1})
                device = request['context']['device']
                del device['gpu' if axis == 'gpu' else 'cpu']
                self.reject_strategy(request)
        request = self.strategy_request('profile', 'fast', {'little': 1200000})
        request['context']['device']['cpu'].pop()
        self.reject_strategy(request)

    def test_v3_profile_cap_and_smart_no_opp_upload_required(self):
        for mode in ('cap', 'smart'):
            current = {'little': 2400000, 'big': 3600000, 'gpu': 1000}
            request = self.strategy_request('profile', 'music', current, mode, requestId='profile-' + mode)
            request['context']['device']['cpu'].reverse()
            expected = self.strategy_reply({'little': -1, 'big': 0, 'gpu': 1})
            status, result = self.http('/ai/tune', request, self.token)
            self.assertEqual((status, result.get('recommendation')), (200, expected), result)
            wire = json.loads(self.model.calls[-1][2]['messages'][1]['content'])
            self.assertEqual(wire['strategy']['current'], current)
            self.assertEqual(wire['context']['config']['profile'], 'music')

    def reject_strategy_reply(self, request):
        status, result = self.http('/ai/tune', request, self.token)
        self.assertEqual((status, result.get('error', {}).get('code')), (502, 'AI_INVALID_RESPONSE'), result)
        self.assertEqual(result['quota']['used'], 0)
        self.assertEqual(self.debit(), 150 * len(self.model.calls))

    def test_v3_steps_cover_exactly_current_axes_even_for_zero(self):
        request = self.strategy_request(current={'little': 60, 'gpu': 20})
        for steps in (None, [], {}, {'little': 0}, {'little': 1, 'big': 0}, {'little': 0, 'gpu': 0, 'big': 1}):
            with self.subTest(steps=steps):
                self.strategy_reply(steps)
                self.reject_strategy_reply(request)
        expected = self.strategy_reply({'gpu': 0, 'little': 0})
        code, data = self.http('/ai/tune', request, self.token)
        self.assertEqual((code, data['recommendation'], data['quota']['used']), (200, expected, 1))
        self.assertEqual(self.debit(), 7 * 150)

    def test_v3_rejects_absolute_values_and_non_integer_steps(self):
        request = self.strategy_request(current={'big': 40})
        for step in (-2, 2, 60, 2400000, 1.0, False, True, '0', '-1', [], None):
            with self.subTest(step=step):
                self.strategy_reply({'big': step})
                self.reject_strategy_reply(request)

    def test_v3_rejects_model_added_metadata_and_legacy_changes(self):
        request = self.strategy_request(current={'little': 60})
        self.reject_strategy_reply(request)  # Default provider fixture returns v1 changes.
        for extra in ({'changes': {}}, {'scope': 'device'}, {'strategy': 'smart'}, {'target': 'moderate'},
                      {'current': {'little': 55}}):
            with self.subTest(extra=extra):
                self.strategy_reply({'little': -1}, **extra)
                self.reject_strategy_reply(request)

    def test_v3_rejects_duplicate_keys_wrappers_and_missing_fields(self):
        request = self.strategy_request(current={'gpu': 35})
        for raw in ('{"summary":"保持。","steps":{"gpu":1,"gpu":0}}', '{"steps":{"gpu":0}}', '{"summary":"保持。"}',
                    '```json\n{"summary":"保持。","steps":{"gpu":0}}\n```', '[]', 'null'):
            with self.subTest(raw=raw):
                self.model.raw_content = raw
                self.reject_strategy_reply(request)

    def test_v3_summary_matches_kin_utf16_display_contract(self):
        request = self.strategy_request(current={'gpu': 80})
        for summary in (None, 1, '', ' ', ' 降温', '降温。\u3000', '减少\n发热。', '\u202e降低。', '\ud800',
                        '稳' * 241, '😀' * 121):
            with self.subTest(summary=summary):
                self.strategy_reply({'gpu': 0}, summary)
                self.reject_strategy_reply(request)
        expected = self.strategy_reply({'gpu': 0}, '稳' * 240)
        self.assertEqual(self.http('/ai/tune', request, self.token)[1]['recommendation'], expected)

    def test_v3_guest_invalid_reply_releases_slot_for_identical_retry(self):
        request = self.strategy_request('profile', 'balance', {'gpu': 800}, 'cap', installation='ca' * 16)
        self.strategy_reply({'gpu': 700})
        code, data = self.http('/ai/guest/tune', request)
        self.assertEqual((code, data['error']['code'], data['quota']['remaining']), (502, 'AI_INVALID_RESPONSE', 3))
        self.assertEqual(self.debit(), 150)
        expected = self.strategy_reply({'gpu': -1})
        code, data = self.http('/ai/guest/tune', request)
        self.assertEqual((code, data['recommendation'], data['quota']['remaining']), (200, expected, 2))
        self.assertEqual(self.debit(), 300)

    def test_v3_replay_after_restart_and_full_digest_conflicts(self):
        request = self.strategy_request(goal='  续航优先。 ')
        self.strategy_reply({'little': -1, 'big': 0, 'gpu': 0})
        first = self.http('/ai/tune', request, self.token)
        self.assertEqual(first[0], 200, first)
        self.app.store = Store(self.path, lambda: self.now)
        self.app.provider = None
        strategy = request['strategy']
        context = request['context']
        replay = dict(request, goal='续航优先。', strategy=dict(strategy, current={'gpu': 0, 'big': 70, 'little': 60}))
        self.assertEqual(self.http('/ai/tune', replay, self.token), first)
        for changed in (dict(request, strategy=dict(strategy, target='heavy')),
                        dict(request, strategy=dict(strategy, current=dict(strategy['current'], big=71))),
                        dict(request, context=dict(context, device=dict(context['device'], model='Other Phone'))),
                        dict(request, context=dict(context, config=dict(context['config'], cpuBigPct=84))),
                        dict(request, goal='滑动优先。'), dict(request, telemetry={'batteryPct': 83}),
                        {k: v for k, v in request.items() if k != 'strategy'}):
            code, data = self.http('/ai/tune', changed, self.token)
            self.assertEqual((code, data['error']['code']), (409, 'REQUEST_ID_CONFLICT'))
        self.assertEqual((len(self.model.calls), self.debit()), (1, 150))

    def test_v3_guest_and_v2_share_quota_and_retry_identity(self):
        installation = '43' * 16
        request = self.strategy_request(installation=installation)
        self.strategy_reply({'little': 0, 'big': 1, 'gpu': 0})
        first = self.http('/ai/guest/tune', request)
        self.assertEqual(first[0], 200, first)
        self.assertEqual(self.http('/ai/guest/tune', request), first)
        changed = dict(request, strategy=dict(request['strategy'], target='deep_idle'))
        code, data = self.http('/ai/guest/tune', changed)
        self.assertEqual((code, data['error']['code']), (409, 'REQUEST_ID_CONFLICT'))
        self.assertEqual((len(self.model.calls), self.debit()), (1, 150))
        del self.model.raw_content
        self.model.changes = {'FSM_BATTERY_BIAS': 200}
        current = {'FSM_BATTERY_BIAS': 100, 'FSM_LEARN_PROGRESS': -1, 'FSM_LEARN_RATE': 80}
        legacy = dict(request, requestId='legacy-002', telemetry={'current': current})
        del legacy['strategy']
        code, data = self.http('/ai/guest/tune', legacy)
        self.assertEqual((code, data['recommendation']['scope'], data['quota']['used']), (200, 'device', 2))
        self.assertEqual(self.http('/ai/guest/quota', {'installation': installation})[1]['quota']['remaining'], 1)

    def test_v3_invalid_guest_never_creates_account_or_reserves(self):
        request = self.strategy_request(installation='ba' * 16)
        with patch.object(self.store, 'reserve', wraps=self.store.reserve) as reserve:
            for bad in (dict(request, answers={}), dict(request, installation='0' * 32),
                        dict(request, telemetry={'current': {}}), dict(request, strategy=None)):
                self.assertEqual(self.http('/ai/guest/tune', bad)[0], 400)
            reserve.assert_not_called()
        self.assertIsNone(self.store.guest(request['installation']))
        self.assertEqual((len(self.model.calls), self.debit()), (0, 0))

    def test_v3_steps_are_not_accepted_by_v1_or_v2(self):
        self.strategy_reply({'big': -1})
        context = self.strategy_request()['context']
        for code, data in (self.tune(1), self.contextual_tune(context, {}, index=2)):
            self.assertEqual((code, data['error']['code'], data['quota']['used']), (502, 'AI_INVALID_RESPONSE', 0))
        del self.model.raw_content
        self.assertEqual(set(self.tune(1)[1]['recommendation']), {'summary', 'changes'})
        self.model.changes = {'FSM_ALPHA': 600}
        self.assertEqual(self.contextual_tune(context, {}, index=2)[1]['recommendation'],
                         {'summary': '降低调度频率。', 'changes': self.model.changes, 'scope': 'device', 'strategy': 'smart'})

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
        with closing(sqlite3.connect(self.path)) as db, db:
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
        with closing(sqlite3.connect(self.path)) as db, db:
            row = db.execute('SELECT debited FROM ai_token_days WHERE day=?',
                             (day or calendar(self.now)[0],)).fetchone()
        return row[0] if row else 0

    def seed_debit(self, value):
        with closing(sqlite3.connect(self.path)) as db, db:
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
        with closing(sqlite3.connect(self.path)) as db, db:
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
        with closing(sqlite3.connect(self.path)) as db, db:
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
