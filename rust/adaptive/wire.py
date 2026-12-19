# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Route the build copy's policy transitions to Rust, retaining C sampling."""
from hashlib import sha256
from pathlib import Path


# Pin the complete C layout (including member order) and replaced logic. Refuse
# upstream drift, including a repeated invocation on an already-wired copy.
_HEADER = "0700596cf606c981e4c17c41f2b297689213841c96518f4e13f73d0ecc62d006"
_SOURCE = "6eb5f7a0e579010ee524d9c9747bb7799f741319f4cb7819798900fff01e1fd8"


def _verified(path, digest):
    text = path.read_text(encoding="utf-8")
    if sha256(text.encode("utf-8")).hexdigest() != digest:
        raise ValueError(f"{path}: unexpected adaptive reference; review ABI and transitions")
    return text


def _replace(text, start, stop, replacement):
    if text.count(start) != 1 or text.count(stop) != 1:
        raise ValueError(f"missing or ambiguous adaptive anchors: {start!r}, {stop!r}")
    first = text.index(start)
    end = text.index(stop, first + len(start))
    return text[:first] + replacement + text[end:]


def wire(root):
    path = root / "adapt.c"
    _verified(root / "adapt.h", _HEADER)
    text = _verified(path, _SOURCE)
    abi = Path(__file__).with_name("abi.h").read_text(encoding="utf-8")
    text = _replace(
        text,
        "/* ---- 纯步进逻辑：喂数就能验，不碰任何文件 ---------------------------- */",
        "void adapt_apply_gated(",
        abi + """
int batt_cut_pct(int capacity, int charging, const struct adapt_cfg *c) {
  return rs_ad_batt_cut_pct(capacity, charging, c);
}

void adapt_apply_cap(struct adapt *a, const struct adapt_cfg *c, int stall, int temp_m,
                     int charging, int capacity, int now, int dt, int allow_base) {
  rs_ad_apply_cap(a, c, stall, temp_m, charging, capacity, now, dt, allow_base);
}

""",
    )
    # The screen-off path bypasses adapt_apply_cap and only uses thermal steps.
    call = "  step_thermal(&g, c, temp);"
    if text.count(call) != 1:
        raise ValueError("unexpected screen-off thermal call")
    text = text.replace(call, "  rs_ad_step_thermal(&g, c, temp);")
    text = _replace(
        text,
        "void adapt_cancel(void) {",
        "int  adapt_delta(void)",
        "void adapt_cancel(void) { rs_ad_cancel(&g); }\n\n",
    )
    path.write_text(text, encoding="utf-8")
