# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
import json
from pathlib import Path
from decisions import NAMES

rows=[]
def add(name,*args):
    assert name in NAMES
    rows.append(dict(fn='sf_'+name,args=args))
for i in [-1,0,1,3,4,5,6,7,8,19,20,25,26,29,30,31,34,35,36,45,47,54,55,56,59,60,64,65,69,70,79,80,84,85,89,90,99,100,101,200]:
    add('energy_demand',10,33,i,20);add('energy_sample_gap',10,8008+i)
    add('energy_learn_delta',i-19,i,i%2);add('energy_allow_relief',1,1,1,0,i%3,0,1)
    add('energy_relief_target',1500000,1800000,i%2);add('energy_policy_pressure',i,i//10,7)
    add('energy_wait_pct',3000,3000+i*10000,1000);add('meter_sane',i*60000,5100000)
    cap=2000000;opp=20000*i
    add('sleep_opp_safe',cap,opp,844800,4512000)
    add('ai_app_min_target',cap,opp,460800);add('profile_limit',cap,opp,500000,4400000)
    for state in range(-1,7):
        add('smart_target',state,i);add('smart_prime_state_step',state,i);add('smart_pct_of',state,i)
    add('smart_thermal_c',79,i);add('thermal_decision',100,i);add('thermal_disputed',101,i)
    add('trend_bump_calc',i,i*200,i%3);add('smart_weight',10*i,-1);add('smart_tuned_alpha',250,10*i,-1,20)
    add('freq_below_half',opp,cap);add('lim_headroom',38,i,2);add('lim_demand',cap,1785600,25,i,12)
    add('screen_value_on',i,i%2);add('cap_from_pct',4512000,3993600,i);add('freq_sane',800000,cap,opp)
    add('cpu_cap_owned',cap,opp);add('cpu_cap_limit_raise',cap,2100000,opp,2200000)
    add('cpu_cap_handoff_target',cap,2100000,opp);add('lim_opp_safe',300000,4000000,cap,opp,600000,800000,29,1)
assert set('sf_'+n for n in NAMES)=={r['fn'] for r in rows}
Path('build/inputs.jsonl').write_text(''.join(json.dumps(r)+'\n' for r in rows))
cli=[(['version'],''),(['ai-context-version'],''),(['status'],''),(['ai-active-mode'],''),(['ai-active-mode','kin-stamp'],''),(['label'],''),(['icon'],''),(['iconpath','/nonexistent/apk'],''),(['labels'],'com.example\t/nonexistent/apk\n'),(['score'],'res/drawable/ic_launcher.png\n'),(['version','多余参数'],''),(['label','/nonexistent/文件.apk'],'')]
Path('build/cli.jsonl').write_text(''.join(json.dumps(dict(name=f'case-{i}-{a[0]}',args=a,stdin=s))+'\n' for i,(a,s) in enumerate(cli)))
