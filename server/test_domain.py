import copy
import json
import unittest

import ai as A

CPU = [
    {"cores": 6, "minKHz": 300000, "maxKHz": 2400000, "capKHz": 2000000, "oppsKHz": [300000, 2000000, 2400000]},
    {"cores": 2, "minKHz": 500000, "maxKHz": 3600000, "capKHz": 3000000, "oppsKHz": [500000, 3000000, 3600000]},
]
DEVICE = {"model": "PLK110", "soc": "SM8850", "androidSdk": 36, "ramMiB": 16384, "cpu": CPU,
          "gpu": {"kind": "kgsl", "model": "Adreno", "maxMHz": 1000, "capMHz": 800,
                  "oppsMHz": [200, 800, 1000], "tunable": True}}
LIMIT = {"CPU_PCT_BIG": 65, "CPU_PCT_MID2": 65, "CPU_PCT_MID": 65, "CPU_PCT_LITTLE": 65,
         "GPU_PCT": 45, "PERF_STRENGTH": 60, "SCREEN_POLICY": 1, "GPU_BOOST_OFF": 0,
         "BIG_MIN": 0, "BIG_OFFLINE": 0}
SMART = {"FSM_BATTERY_BIAS": 0, "FSM_LEARN_PROGRESS": -1, "FSM_LEARN_RATE": 80, "FSM_BOUNDS": 1,
         "FSM_LEARN": 1, "FSM_ALPHA": 0, "FSM_TEMP_IN": 54, "FSM_TEMP_OUT": 48, "COOL_PERF": 1,
         "CHARGE_SAVER": 0, "DRAIN_HIGH": 14}
for _state in ("DEEP", "LIGHT", "MOD", "HEAVY", "SUSTAIN", "GAME"):
    SMART[f"FSM_CPU_{_state}_BIG"] = 60
    SMART[f"FSM_CPU_{_state}_OTHER"] = 60
    SMART[f"FSM_GPU_{_state}"] = 50
APP = {f"{_c}_{_a}": 50 for _c in ("video", "social", "reading", "news", "audio")
       for _a in ("cpu_little", "cpu_big", "gpu")}


def request(domain, config, **extra):
    body = {"requestId": "a" * 32, "preference": "balanced", "domain": domain,
            "telemetry": {"cpuLoadPct": 25, "gpuLoadPct": 10, "temperatureC": 38, "batteryPct": 80},
            "goal": "兼顾续航与流畅", "context": {"device": DEVICE, "config": copy.deepcopy(config)}}
    body.update(extra)
    return body


class DomainTuningTest(unittest.TestCase):
    def test_three_domains_accept_complete_config_and_prompt_bounds(self):
        for domain, config in (("limit", LIMIT), ("smart", SMART), ("app", APP)):
            rid, payload, digest = A.tune_input(request(domain, config))
            self.assertEqual(rid, "a" * 32)
            self.assertEqual(payload["domain"], domain)
            allowed, current = A.domain_settings(payload)
            self.assertGreater(len(allowed), 5)
            self.assertEqual(set(allowed), set(current) & set(allowed))
            instructions, wire = A.domain_prompt(payload, allowed, current)
            body = A.compact({"model": A.GO_MODEL, "stream": False, "max_tokens": A.MAX_OUTPUT_TOKENS,
                              "response_format": {"type": "json_object"},
                              "messages": [{"role": "system", "content": instructions},
                                           {"role": "user", "content": A.compact(wire)}]})
            self.assertLessEqual(len(body.encode()) + A.PROMPT_OVERHEAD, A.PROMPT_TOKEN_BOUND)

    def test_complete_smart_prompt_keeps_all_keys_and_real_opp_endpoints(self):
        data = copy.deepcopy(request('smart', SMART, goal='稳' * 160))
        dev = data['context']['device']
        for row in dev['cpu']:
            row['oppsKHz'] = [row['minKHz'] + 100000 * i for i in range(12)]
        dev['gpu']['oppsMHz'] = list(range(100, 700, 50))
        original = copy.deepcopy(data)
        payload = A.tune_input(data)[1]
        provider = A.Provider('https://opencode.ai/inference/go/openai/v1', A.GO_MODEL, 'fixture')
        def mock(body):
            self.assertLessEqual(len(body) + A.PROMPT_OVERHEAD, A.PROMPT_TOKEN_BOUND)
            wire = json.loads(json.loads(body)['messages'][1]['content'])
            self.assertEqual(wire['goal'], data['goal'])
            self.assertEqual(wire['config'], {k: [v, *A.DOMAIN_SMART[k]] for k, v in SMART.items()})
            for raw, packed in zip(dev['cpu'], wire['device']['cpu']):
                if packed[4]:
                    self.assertEqual(packed[4][::len(packed[4])-1], raw['oppsKHz'][::11])
                    self.assertTrue(set(packed[4]) <= set(raw['oppsKHz']))
            return A.compact({'usage': {'total_tokens': 100}, 'opencode': {'billing_source': 'go'},
                              'model': A.GO_MODEL, 'choices': [{'finish_reason': 'stop', 'message': {
                                  'content': A.compact({'summary': '小幅调整。', 'changes': {'FSM_LEARN_RATE': 90}})}}]}).encode()
        provider.call = mock
        self.assertEqual(provider.suggest(payload)[0]['changes'], {'FSM_LEARN_RATE': 90})
        self.assertEqual(data, original)

    def test_domain_recommendation_allows_multiple_valid_changes(self):
        changed = dict(LIMIT)
        changed["CPU_PCT_BIG"] = 60
        changed["GPU_PCT"] = 42
        changed["SCREEN_POLICY"] = 0
        rid, payload, digest = A.tune_input(request("limit", LIMIT))
        allowed, current = A.domain_settings(payload)
        result = A.domain_recommendation({"summary": "温和收紧上限", "changes": {k: changed[k] for k in
                                           ("CPU_PCT_BIG", "GPU_PCT", "SCREEN_POLICY")}}, allowed, current, "limit")
        self.assertEqual(result["changes"], {"CPU_PCT_BIG": 60, "GPU_PCT": 42, "SCREEN_POLICY": 0})

    def test_domain_rejects_conflicts_bad_ranges_and_mixed_protocol(self):
        for domain, config, change in (
                ("limit", LIMIT, {"BIG_MIN": 1, "BIG_OFFLINE": 1}),
                ("smart", SMART, {"FSM_BATTERY_BIAS": 501}),
                ("smart", SMART, {"FSM_TEMP_OUT": 60}),
                ("app", APP, {"video_gpu": 101})):
            rid, payload, _ = A.tune_input(request(domain, config))
            allowed, current = A.domain_settings(payload)
            with self.assertRaises(ValueError):
                A.domain_recommendation({"summary": "测试调整", "changes": change}, allowed, current, domain)
        body = request("limit", LIMIT)
        body["strategy"] = {"version": 3, "kind": "state", "target": "moderate", "current": {"little": 50}}
        with self.assertRaises(Exception):
            A.tune_input(body)
        body = request("limit", LIMIT)
        bad = copy.deepcopy(LIMIT)
        bad["GPU_PCT"] = 101
        body["context"]["config"] = bad
        with self.assertRaises(Exception):
            A.tune_input(body)

    def test_domain_response_is_bound_to_requested_domain(self):
        rid, payload, _ = A.tune_input(request("smart", SMART))
        allowed, current = A.domain_settings(payload)
        with self.assertRaises(ValueError):
            A.domain_recommendation({"summary": "测试调整", "changes": {"CPU_PCT_BIG": 60}}, allowed, current, "smart")


if __name__ == "__main__":
    unittest.main()
