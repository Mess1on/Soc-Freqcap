# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Build the scalar adapter directly from the C under test; never copy an answer."""
import re
from pathlib import Path

GROUPS = {
    'daily_energy.h': '''energy_demand energy_sample_gap energy_learn_delta
      energy_allow_relief energy_relief_target energy_policy_pressure energy_wait_pct meter_sane sleep_opp_safe''',
    'ai_app_caps.h': 'ai_app_min_target', 'kin_profile.h': 'profile_limit',
    'socfreqd.c': '''smart_target smart_prime_state_step smart_pct_of smart_thermal_c
      thermal_decision thermal_disputed trend_bump_calc smart_weight smart_tuned_alpha
      freq_below_half lim_headroom lim_demand screen_value_on''',
}
# Read-only policy projections, in the same order for C, Rust and callers.
PROJECT = {
    'cap_from_pct': ['hw_max', 'vendor_max'], 'freq_sane': ['hw_min', 'hw_max'],
    'cpu_cap_owned': ['max_owned'], 'cpu_cap_limit_raise': ['max_owned', 'max_before'],
    'cpu_cap_handoff_target': ['max_owned', 'max_before'],
    'lim_opp_safe': ['hw_min', 'hw_max'],
}
GROUPS['socfreqd.c'] += ' ' + ' '.join(PROJECT)
NAMES = [fn for group in GROUPS.values() for fn in group.split()]

def locate(s, name):
    hits = list(re.finditer(r'^(?:static )?(int|long) '+name+r'\(([^;{}]*?)\)\s*\{',s,re.M))
    if len(hits)!=1: raise ValueError((name,len(hits)))
    h=hits[0]; end=s.index('\n}',h.end())+2
    return h,h.group(1), ' '.join(h.group(2).split()), s[h.end()-1:end],end

def adapter(root, dest, wire=False):
    main=(root/'socfreqd.c').read_text()
    lines=['#include <stdint.h>', '#define SF_SESSION_GAP_MS 8000L']
    for macro in 'TD_VETO TD_SKIN_LIMIT TD_JUNCTION_HW LRN_CONF_LOW LRN_CONF_HIGH'.split():
        lines.append(re.search('^#define '+macro+r'\s+\d+',main,re.M)[0])
    tab=re.search(r'static const int kSmartFrac\[SMART_STATE_COUNT\] = \{[^}]*\};',main)[0]
    lines += ['enum { SMART_DEEP_IDLE = 0, SMART_STATE_COUNT = 6 };',tab]
    decl=[]
    for file, group in GROUPS.items():
        p=root/file
        s=p.read_text()
        for name in group.split():
            h,ty,args,body,end=locate(s,name)
            call=[a.split()[-1] for a in args.split(',')]
            if name in PROJECT:
                assert args.startswith('const struct policy *p, ')
                args=', '.join('long '+key for key in PROJECT[name])+args[args.index(','):]
                call=['p->'+key for key in PROJECT[name]]+call[1:]
                body=body.replace('cpu_cap_owned(p,','cpu_cap_owned(max_owned,').replace('freq_sane(p,','freq_sane(hw_min, hw_max,')
                for field in PROJECT[name]: body=body.replace('p->'+field,field)
                assert 'p->' not in body
            for fn in NAMES:body=re.sub(r'\b'+fn+r'\(', 'sf_'+fn+'(',body)
            proto=f'{ty} sf_{name}({args})'
            lines.append(proto+' '+body);decl.append(proto+';')
            s=s[:h.end()]+'\n  return sf_'+name+'('+', '.join(call)+');\n}'+s[end:]
        if wire: p.write_text('#include "sf_decisions.h"\n'+s)
    if wire:(root/'sf_decisions.h').write_text('#pragma once\n'+'\n'.join(decl)+'\n')
    else:dest.write_text('\n\n'.join(lines)+'\n')

if __name__=='__main__':
    adapter(Path('src'), Path('build/oracle/decision.c'))
