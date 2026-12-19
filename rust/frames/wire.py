# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Redirect only the build copy of fas_plan.h. No fallback on source drift."""
from hashlib import sha256
import re


_HASH = 'fe192ad3ba0f3eccfc3c2056f9528f68f47e116bb3bbf6bbe2af05c952b00460'
_ARGS = {
    'uint': 'p,out', 'value': 's,out', 'pkg': 's', 'excluded': 'text,pkg',
    'decode': 'ring,text,now,batch', 'band': 'c,period',
    'goals_for': 'fps,period,t', 'learn': 'c,b,period,held', 'measure': 'e',
    'compare_dt': 'x,y', 'correct': 'c,b,g', 'evaluate': 'e,b,g,limited,result',
    'table': 'buf,out,limit', 'neighbor': 'freqs,boost,floor,base',
}
# In the pinned header only a function's closing brace starts a line by itself.
_FUNCTION = re.compile(
    r'^static ([a-z_ ]+) fas_(\w+)(\([^{};]*\)) \{\n.*?^\}$', re.M | re.S
)
_LAYOUT = '''
_Static_assert(sizeof(long)==8 && sizeof(int)==4 && sizeof(double)==8,
               "FAS bridge requires LP64");
_Static_assert(sizeof(struct fas_tuning)==20 && sizeof(struct fas_goal)==16 &&
               sizeof(struct fas_stats)==24 && sizeof(struct fas_ring)==16 &&
               sizeof(struct fas_batch)==1032 && sizeof(struct fas_cadence)==2600 &&
               sizeof(struct fas_epoch)==16416 && sizeof(struct fas_correction)==2576,
               "FAS bridge layout mismatch");
'''


def wire(root):
    header = root / 'fas_plan.h'
    text = header.read_text(encoding='utf-8')
    if sha256(text.encode('utf-8')).hexdigest() != _HASH:
        raise ValueError(f'{header}: unexpected FAS reference, review layouts and semantics')
    seen = []

    def bridge(match):
        result, key, parameters = match.groups()
        seen.append(key)
        name = f'fas_{key}'
        # Return the two C enums via plain 32-bit integers.
        abi = 'int' if result.startswith('enum ') else result
        cast = f'({result})' if abi != result else ''
        return (f'extern {abi} rs_{name}{parameters};\n'
                f'static inline {result} {name}{parameters} {{\n'
                f'  return {cast}rs_{name}({_ARGS[key]});\n}}')

    text = _FUNCTION.sub(bridge, text)
    if seen != list(_ARGS) or text.count('\n#endif') != 1:
        raise ValueError(f'{header}: unexpected function markers: {seen}')
    header.write_text(text.replace('\n#endif', _LAYOUT + '#endif'), encoding='utf-8')
