// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Never turn a path, an arbitrary window title or a truncated suffix into an app.

pub(crate) fn valid(s: &str) -> bool {
    s.len() < 256 && s.contains('.') && s.split('.').all(|part| {
        part.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

pub(crate) fn base(s: &str) -> Option<&str> {
    let name = if let Some((pkg, suffix)) = s.split_once(':') {
        if suffix.is_empty() || suffix.starts_with("sandboxed_process")
            || suffix.starts_with("privileged_process")
            || !suffix.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$'))
        {
            return None;
        }
        pkg
    } else {
        s
    };
    valid(name).then_some(name)
}

pub(crate) fn home(s: &str) -> bool {
    s == "com.miui.home" || s.contains("launcher")
}

pub(crate) fn assistant(s: &str) -> bool {
    ["gamespace", "gameassist", "gameopt", "gamecenter", "oplus.games", "coloros.games"]
        .iter().any(|&key| s.contains(key))
}

pub(crate) fn auxiliary(s: &str) -> bool {
    !home(s) && (assistant(s) || matches!(s,
        "com.android.systemui" | "com.oplus.systemui" | "com.coloros.systemui"
        | "com.android.incallui" | "com.tencent.wetype" | "com.tencent.qqpinyin"
        | "com.oplus.keyboard" | "com.android.phone" | "com.android.intentresolver"
        | "com.omarea.vtools" | "bin.mt.plus" | "bin.mt.plus.canary"
        | "com.coloros.colordirectservice" | "com.coloros.assistantscreen"
        | "com.oplus.eyeprotect" | "com.coloros.safecenter")
        || ["inputmethod", ".ime", "sogou", "baidu.input", "iflytek", "accessibility", "ttsengine"]
            .iter().any(|&key| s.contains(key)))
}

pub(crate) fn passive_worker(s:&str)->bool {
    !assistant(s) && !["systemui","incallui","phone","launcher","camera","game","permissioncontroller","installer","overlay","float","voiceassistant"].iter().any(|x|s.contains(x))
        && (["inputmethod",".ime","sogou","baidu.input","iflytek","accessibility"].iter().any(|x|s.contains(x))
            || matches!(s,"com.oplus.keyboard"|"com.tencent.wetype"|"com.tencent.qqpinyin"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atoms_not_substrings() {
        assert_eq!(base("com.test.S2_game:remote"), Some("com.test.S2_game"));
        assert_eq!(base("android.webkit:sandboxed_process0"), None);
        assert!(home("com.miui.home") && !auxiliary("com.android.launcher3"));
        assert!(auxiliary("com.vendor.gameassist") && auxiliary("com.tencent.wetype"));
        for bad in ["", "ok", ".bad", "bad.", "a..b", "com.2x", "a/b.c", "a.b:bad", "a.b;rm"] {
            assert!(!valid(bad));
        }
        assert!(!valid(&format!("com.{}", "a".repeat(252))));
    }
}
