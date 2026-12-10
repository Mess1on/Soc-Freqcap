package com.mess1on.socfreqcap

import android.util.Log
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * root 通道：全部走 `su -c <cmd>`。
 *
 * 三条约束（真机踩出来的）：
 * 1) stdout / stderr 必须各自起线程读，否则另一路写满 64KB 会堵死子进程；
 * 2) 必须有超时（首次 su 会弹授权框，用户不理就永远不返回）；
 * 3) 超时后要 destroy，不能只放弃等待，否则每超时一次留一个僵尸 root 进程。
 */
object RootShell {

    fun interface Callback {
        fun onResult(r: Result)
    }

    data class Result(
        @JvmField val code: Int,
        @JvmField val out: String?,
        @JvmField val err: String?,
        @JvmField val timeout: Boolean,
        @JvmField val ms: Long
    ) {
        fun ok(): Boolean = !timeout && code == 0

        fun why(): String {
            if (timeout) return "执行超时"
            val e = err?.trim().orEmpty()
            return if (e.isNotEmpty()) e else "退出码 $code"
        }

        fun firstLine(): String {
            val o = out?.trim().orEmpty()
            val nl = o.indexOf('\n')
            return if (nl < 0) o else o.substring(0, nl)
        }
    }

    private val POOL = Executors.newCachedThreadPool { r ->
        Thread(r, "sf-root").apply { isDaemon = true }
    }

    private val TIMER = Executors.newSingleThreadScheduledExecutor { r ->
        Thread(r, "sf-root-timer").apply { isDaemon = true }
    }

    /**
     * 不能只写 "su" 让 PATH 去解析：KernelSU 的 su_compat 在内核拦 execve，
     * 拦的是绝对路径；`/system/bin/su` 在应用 mount namespace 里可能 stat 不到。
     */
    private val SU_PATHS = arrayOf(
        "/system/bin/su", "/system/xbin/su", "/sbin/su", "/debug_ramdisk/su", "su",
        "/data/adb/ksu/bin/su", "/data/adb/ap/bin/su", "/data/adb/magisk/su"
    )

    @Volatile
    private var sSuPath: String? = null

    @JvmStatic
    fun exec(cmd: String, timeoutMs: Long, cb: Callback?) {
        POOL.execute {
            val r = execSync(cmd, timeoutMs)
            cb?.onResult(r)
        }
    }

    /** 同步执行。不要在主线程调用。 */
    @JvmStatic
    fun execSync(cmd: String, timeoutMs: Long): Result {
        val t0 = System.currentTimeMillis()
        var p: Process? = null
        var outG: StreamGobbler? = null
        var errG: StreamGobbler? = null
        var lastErr: String? = null

        val order = sSuPath?.let { arrayOf(it) } ?: SU_PATHS
        for (su in order) {
            try {
                p = ProcessBuilder(su, "-c", cmd).start()
                sSuPath = su
                break
            } catch (e: Exception) {
                lastErr = su + ": " + e.message
            }
        }
        if (p == null) {
            Log.e("sf-root", "起不来 su：$lastErr")
            return Result(-1, "", "su 不可用：$lastErr", false, System.currentTimeMillis() - t0)
        }

        try {
            outG = StreamGobbler(p.inputStream).also { it.start() }
            errG = StreamGobbler(p.errorStream).also { it.start() }

            val fp = p
            val killed = AtomicBoolean(false)
            val killer: ScheduledFuture<*> = TIMER.schedule({
                killed.set(true)
                try {
                    fp.destroy()
                } catch (ignored: Throwable) {
                }
            }, timeoutMs, TimeUnit.MILLISECONDS)

            val code: Int
            try {
                code = p.waitFor()
            } finally {
                killer.cancel(false)
            }
            outG.join(2000)
            errG.join(2000)

            return Result(
                code, outG.text(), errG.text(), killed.get(),
                System.currentTimeMillis() - t0
            )
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            return Result(
                -1, outG?.text() ?: "", "被中断", false,
                System.currentTimeMillis() - t0
            )
        } catch (e: Exception) {
            return Result(
                -1, outG?.text() ?: "", e.message ?: e.toString(), false,
                System.currentTimeMillis() - t0
            )
        } finally {
            try {
                p.destroy()
            } catch (ignored: Throwable) {
            }
        }
    }

    /** 是否已经拿到 root（会触发一次授权框）。 */
    @JvmStatic
    fun haveRoot(): Boolean {
        val r = execSync("id", 60000)
        return r.ok() && r.out?.contains("uid=0") == true
    }

    private class StreamGobbler(private val input: InputStream) : Thread() {
        private val buf = ByteArrayOutputStream()

        init {
            isDaemon = true
        }

        override fun run() {
            val b = ByteArray(4096)
            try {
                while (true) {
                    val n = input.read(b)
                    if (n <= 0) break
                    // 只留最后 512KB：日志类命令可能吐很多
                    if (buf.size() < 512 * 1024) buf.write(b, 0, n)
                }
            } catch (ignored: Exception) {
            } finally {
                try {
                    input.close()
                } catch (ignored: Exception) {
                }
            }
        }

        fun text(): String = String(buf.toByteArray())
    }
}
