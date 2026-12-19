# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Insert the smart policy adapter only into the hybrid build's source copy."""
from pathlib import Path
import re


def wire(root):
    path = root / 'socfreqd.c'
    text = path.read_text(encoding='utf-8')
    head, sample = Path(__file__).with_name('bridge.h').read_text(
        encoding='utf-8').split('/* SMART_SAMPLE_BRIDGE */')
    if 'rs_sm_caps(' in text:
        raise ValueError('smart policy already wired')

    def replace(name, marker, call, before=''):
        nonlocal text
        pattern = rf'^static (?:void|int|long) {name}\([^;{{}}]*\) \{{'
        hits = list(re.finditer(pattern, text, re.M))
        if len(hits) != 1:
            raise ValueError((name, len(hits)))
        h = hits[0]
        end = text.index('\n}', h.end()) + 2
        body = text[h.end():end]
        if marker not in body or '\nstatic ' in body:
            raise ValueError(f'changed smart function: {name}')
        result = before + h[0] + '\n  ' + call + ';\n}' if call else ''
        text = text[:h.start()] + result + text[end:]

    for name, token in [('fsm_blend', 'bat - bal'), ('fsm_lerp', '0.5f'),
                        ('fsm_scale_khz', 'long scaled'), ('fsm_clamp_floor_hz', 'return khz_hz')]:
        replace(name, token, None)
    replace('fsm_caps_at', 'fsm_scale_khz(',
            'sm_caps_bridge(slot, state, hw_max, hw_min, out_max, out_min, a)', head)
    replace('smart_effective_state', 'prime_state < state',
            'return rs_sm_effective(tierkey, global_state, prime_state, m)')
    replace('smart_pct_for_state', 'kSmartFracM2Big',
            'return sm_pct_bridge(tierkey, m, state)')
    replace('smart_fsm_desired', 'loadavg1_x100()',
            'return sm_desired_bridge(cpu, gpu, temp, fg_not_game, screen_on)', sample)
    replace('smart_tick_ex', 'smart_fsm_desired(',
            'return sm_tick_bridge(busy, gpu, temp, screen_on, app_switch, below_half, fg_not_game)')
    path.write_text(text, encoding='utf-8')
