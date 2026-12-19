# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
from hashlib import sha256
import re


def wire(root):
    path=root/'thread_plan.h'
    source=path.read_text()
    assert sha256(source.encode()).hexdigest()=='c7c2f73bf733cf0638951831e912ead52519f0498d1fbf5527633fd0b1440b82'
    calls={
        'ta_cpulist':'rs_cpulist(s)',
        'ta_choose':'rs_choose(online,score)',
        'ta_zone':'rs_zone(p,role,mode)',
        'ta_target':'rs_target(p,zone,allowed,before)',
        'ta_load_ok':'rs_load_ok(role,owned,run,wait,span)',
        'ta_light':'rs_light(role,owned,old_ticks,ticks,dt_ms,hz)',
        'ta_parse_runtime':'rs_runtime(s)',
        'ta_runtime_ok':'rs_runtime_ok(role,owned,old,cur,ticks0,ticks1,dt,hz)',
    }
    for name,call in calls.items():
        m=re.search(r'^static ([a-z_ ]+) '+name+r'(\([^;{}]*?\)) \{',source,re.M)
        if not m:raise ValueError(name)
        end=source.index('\n}',m.end())+2
        ty,args=m.groups()
        proto='extern '+ty+' '+call.split('(')[0]+args.replace('enum ta_role','int')+';\n'
        source=source[:m.start()]+proto+m[0]+'\n  return '+call+';\n}'+source[end:]
    path.write_text(source.replace('#endif','''_Static_assert(sizeof(struct ta_plan)==56 && sizeof(struct ta_runtime)==24 &&
               sizeof(ta_mask)==8 && TA_CPUS==64, "thread plan ABI");
#endif'''))
