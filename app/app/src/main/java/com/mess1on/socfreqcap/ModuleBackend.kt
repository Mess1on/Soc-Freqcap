package com.mess1on.socfreqcap

/** Locate the installed module. Opening the controller never starts or replaces it. */
object ModuleBackend {
    private const val ID = "soc_freqcap"
    private val roots = listOf("/data/adb/modules/$ID", "/data/adb/ap/modules/$ID")

    data class Connection(val module: String?, val error: String? = null, val incomplete: Boolean = false)

    fun connect(): Connection {
        // One root request: ask for permission and locate only the active directory.
        // A module staged under modules_update does not own the running daemon.
        val probe = roots.joinToString("; ") { path ->
            "if [ -x '$path/socfreqd' ] && [ -f '$path/webroot/api.sh' ]; then " +
                "printf '%s\\n' '$path'; exit 0; fi"
        }
        val check = roots.joinToString(" || ") { "[ -d '$it' ]" }
        val r = RootShell.execSync("[ \"\$(id -u)\" = 0 ] || exit 77; $probe; $check && exit 78; exit 0", 60000)
        if (!r.ok()) return Connection(null, when (r.code) {
            77 -> "未获得 root 权限"
            78 -> "已找到模块目录，但缺少可执行守护或 WebUI 后端，请在管理器检查安装。"
            else -> r.why()
        }, incomplete = r.code == 78)
        return Connection(r.out.orEmpty().lineSequence().map(String::trim).firstOrNull { it in roots })
    }
}
