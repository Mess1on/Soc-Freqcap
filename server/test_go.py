# SPDX-License-Identifier: GPL-3.0-only
import json
import unittest
from unittest.mock import patch
from types import SimpleNamespace
from ai import GO_MODEL, Provider, ProviderError

BASE='https://opencode.ai/inference/go/openai/v1'
PAYLOAD={'preference':'battery','telemetry':{'current':{'FSM_ALPHA':200}}}

class GoTest(unittest.TestCase):
    def test_requires_exact_target_and_uses_go_json_flag(self):
        with self.assertRaises(ValueError):
            Provider(BASE,'deepseek-v4-pro','test')
        with self.assertRaises(ValueError):
            Provider(BASE+'/admin',GO_MODEL,'test')
        p=Provider(BASE,GO_MODEL,'test')
        valid={'model':GO_MODEL,'usage':{'total_tokens':141,'opencode':{'billing_source':'go'}},
               'choices':[{'finish_reason':'stop','message':{'content':'{"summary":"提高省电偏向。","changes":{"FSM_ALPHA":340}}'}}]}
        with patch.object(p,'call',return_value=json.dumps(valid).encode()) as call:
            self.assertEqual(p.suggest(PAYLOAD)[1],141)
            b=json.loads(call.call_args.args[0]); self.assertEqual(b['thinking'],{'type':'disabled'})
            self.assertEqual(b['max_tokens'],650); self.assertFalse(b['stream'])
        for bad in (None,'payg'):
            valid['usage']['opencode']={'billing_source':bad}
            with patch.object(p,'call',return_value=json.dumps(valid).encode()):
                with self.assertRaises(ProviderError) as caught: p.suggest(PAYLOAD)
                self.assertEqual(caught.exception.code,'AI_PROVIDER_BILLING')
                self.assertEqual(caught.exception.total_tokens,141)

    def test_go_headers_are_service_local(self):
        p=Provider(BASE,GO_MODEL,'synthetic'); sock=SimpleNamespace(shutdown=lambda _:None)
        class R:
            status=200; length=2
            headers=SimpleNamespace(get_content_type=lambda:'application/json', get=lambda _,default:default)
            def read(self,_): return b'{}'
            def __enter__(self): return self
            def __exit__(self,*_): pass
        class Conn:
            def __init__(self,*_,**kwargs): self.sock=sock
            def connect(self): pass
            def close(self): pass
            def getresponse(self): return R()
            def request(self,method,path,body,headers):
                self.got=(method,path,body,headers); all_requests.append(self.got)
        all_requests=[]
        import time
        with patch('ai.http.client.HTTPSConnection',Conn):
            for _ in range(2): self.assertEqual(p.exchange(b'{}',time.monotonic()+1),b'{}')
        self.assertNotEqual(all_requests[0][3]['x-opencode-session'],all_requests[1][3]['x-opencode-session'])
        self.assertEqual(all_requests[0][3]['User-Agent'],'Soc-Freqcap/2.5-preview')
