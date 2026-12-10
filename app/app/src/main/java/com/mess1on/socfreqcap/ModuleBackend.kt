package com.mess1on.socfreqcap

/** Locate the installed module without starting it or using staged code. */
object ModuleBackend {
    private const val ID = "soc_freqcap"
    private val roots = listOf("/data/adb/modules", "/data/adb/ap/modules", "/data/adb/ksu/modules")
    private val endpoints = setOf("api.sh", "app/api.sh", "webroot/api.sh")
    /** Concrete install paths accepted by the JS bridge when it hands over a target app. */
    internal val moduleRoots get() = roots.map { "${'$'}it/${'$'}ID" }

    data class Connection(
        val module: String? = null, val apiPath: String? = null,
        val error: String? = null, val issue: String? = null,
    )

    private val probe = """
        [ "${'$'}(id -u)" = 0 ] || exit 77
        incomplete=0
        module_id() {
          [ -f "${'$'}1/module.prop" ] && grep -qx 'id=soc_freqcap' "${'$'}1/module.prop" 2>/dev/null
        }
        probe_module() {
          d=${'$'}1
          module_id "${'$'}d" || return 1
          for rel in api.sh app/api.sh webroot/api.sh; do
            if [ -f "${'$'}d/${'$'}rel" ] && [ -r "${'$'}d/${'$'}rel" ]; then
              printf '__SF_MODULE__\t%s\t%s\n' "${'$'}d" "${'$'}rel"
              return 0
            fi
          done
          incomplete=1
          return 1
        }
        for r in ${roots.joinToString(" ")}; do probe_module "${'$'}r/$ID" && exit 0; done
        for r in ${roots.joinToString(" ")}; do
          for d in "${'$'}r"/*; do probe_module "${'$'}d" && exit 0; done
        done
        [ "${'$'}incomplete" = 0 ] || { printf '__SF_INCOMPLETE__\n'; exit 0; }
        for r in ${roots.joinToString(" ")}; do
          for d in "${'$'}{r}_update"/*; do
            if module_id "${'$'}d"; then printf '__SF_PENDING__\n'; exit 0; fi
          done
        done
        printf '__SF_MISSING__\n'
    """.trimIndent()

    fun connect(): Connection {
        val r = RootShell.execSync(probe, 60000)
        if (!r.ok()) return Connection(error = if (r.code == 77) "未获得 Root 权限" else r.why())
        val record = r.out.orEmpty().lineSequence().firstOrNull { it.startsWith("__SF_") }
        val fields = record?.split('\t').orEmpty()
        if (fields.size == 3 && fields[0] == "__SF_MODULE__" && fields[2] in endpoints &&
            roots.any { root -> fields[1].substringBeforeLast('/') == root } &&
            fields[1].substringAfterLast('/') !in setOf("", ".", "..")) {
            return Connection(fields[1], "${fields[1]}/${fields[2]}")
        }
        return when (record) {
            "__SF_MISSING__" -> Connection()
            "__SF_INCOMPLETE__" -> Connection(error = "已找到模块，但缺少可读取的控制后端，请在管理器重新安装配套模块。", issue = "模块安装不完整")
            "__SF_PENDING__" -> Connection(error = "模块已安装到待生效目录。请按管理器提示重启后，回来点重新检查。", issue = "模块等待重启")
            else -> Connection(error = "未收到完整的模块检查结果，请重新检查。", issue = "模块检查未完成")
        }
    }
}
