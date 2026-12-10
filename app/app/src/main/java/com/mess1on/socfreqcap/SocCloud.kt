// SPDX-License-Identifier: GPL-3.0-only
package com.mess1on.socfreqcap

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.net.URL
import java.security.KeyStore
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.net.ssl.HttpsURLConnection

/** A bounded native transport. JS can request operations, but never sees the bearer or a URL field. */
internal object SocCloud {
    private const val BASE = BuildConfig.SOC_API_BASE
    private const val JSON = "application/json; charset=utf-8"
    private const val RESPONSE_LIMIT = 16384
    private val sessionPattern = Regex("[A-Za-z0-9_-]{43}")
    private val namePattern = Regex("[a-z0-9_][a-z0-9_.-]{2,31}")
    private val errorPattern = Regex("[A-Z_]{1,64}")
    private val dates = Regex("[0-9]{4}-[0-9]{2}-[0-9]{2}")
    private val tuning = mapOf("FSM_ALPHA" to 0..1000, "FSM_TICK_S" to 1..10, "FSM_LEARN_RATE" to 10..500)
    private val smartTuning = mapOf("FSM_ALPHA" to 0..1000, "FSM_LEARN_RATE" to 10..500)
    private val fixedTuning = mapOf("CPU_PCT_BIG" to 35..100, "CPU_PCT_MID2" to 35..100,
        "CPU_PCT_MID" to 35..100, "CPU_PCT_LITTLE" to 35..100, "GPU_PCT" to 30..100)
    private val appTuning = mapOf("APP_CPU_BIG_PCT" to 35..100, "APP_CPU_OTHER_PCT" to 35..100, "APP_GPU_PCT" to 30..100)
    private val packagePattern = Regex("[A-Za-z0-9_]+(?:\\.[A-Za-z0-9_]+)+")
    private val work = ThreadPoolExecutor(1, 1, 0, TimeUnit.MILLISECONDS, ArrayBlockingQueue(4)) { r ->
        Thread(r, "sf-cloud").apply { isDaemon = true }
    }

    private enum class Op(val path: String, val post: Boolean, val auth: Boolean, val body: Boolean) {
        REGISTER("/auth/register", true, false, true), LOGIN("/auth/login", true, false, true),
        ME("/auth/me", false, true, false), LOGOUT("/auth/logout", true, true, false),
        TUNE("/ai/tune", true, true, true)
    }

    fun submit(context: Context, action: String, raw: String, done: (JSONObject) -> Unit) {
        val op = when (action) {
            "register" -> Op.REGISTER
            "login" -> Op.LOGIN
            "me" -> Op.ME
            "logout" -> Op.LOGOUT
            "tune" -> Op.TUNE
            else -> null
        }
        if (op == null || raw.length > 4096) { done(failure("BAD_REQUEST")); return }
        if (BASE.isEmpty()) { done(failure("BACKEND_NOT_CONFIGURED")); return }
        val app = context.applicationContext
        try {
            work.execute {
                val result = try { operate(app, op, raw) }
                catch (_: IOException) { failure("NETWORK_ERROR") }
                catch (_: VaultFailure) { failure("SESSION_STORAGE") }
                catch (_: Exception) { failure("BAD_RESPONSE") }
                done(result)
            }
        } catch (_: RejectedExecutionException) { done(failure("CLIENT_BUSY")) }
    }

    private fun failure(code: String, quota: JSONObject? = null) = JSONObject()
        .put("ok", false).put("error", code).apply { if (quota != null) put("quota", quota) }

    private fun readBounded(stream: java.io.InputStream?): JSONObject {
        if (stream == null) throw IllegalArgumentException()
        return stream.use { input ->
            val out = ByteArrayOutputStream()
            val buf = ByteArray(2048)
            while (true) {
                val len = input.read(buf)
                if (len < 0) break
                if (out.size() + len > RESPONSE_LIMIT) throw IllegalArgumentException()
                out.write(buf, 0, len)
            }
            JSONObject(out.toString("UTF-8"))
        }
    }

    private fun integer(obj: JSONObject, field: String, range: IntRange): Int {
        val value = obj.get(field)
        require(value is Int && value in range)
        return value
    }

    private fun quota(data: JSONObject): JSONObject {
        val limit = integer(data, "limit", 3..3)
        val used = integer(data, "used", 0..limit)
        val remaining = integer(data, "remaining", 0..limit)
        val day = data.getString("day")
        require(used + remaining == limit && dates.matches(day))
        return JSONObject().put("limit", limit).put("used", used).put("remaining", remaining).put("day", day)
    }

    private fun identity(data: JSONObject): JSONObject {
        val username = data.getJSONObject("user").getString("username")
        require(namePattern.matches(username))
        return JSONObject().put("user", JSONObject().put("username", username))
            .put("quota", quota(data.getJSONObject("quota")))
    }

    private fun suggestion(data: JSONObject, input: JSONObject): JSONObject {
        val result = data.getJSONObject("recommendation")
        val text = result.getString("summary")
        require(text.isNotBlank() && text.length <= 640)
        val changeSet = result.getJSONObject("changes")
        val clean = JSONObject().put("summary", text)
        val counters = JSONObject()
        val context = input.optJSONObject("context")
        val keys = if (context == null) {
            require(!result.has("scope") && !result.has("strategy") && !result.has("target"))
            tuning
        } else {
            val strategy = context.getJSONObject("config").getString("strategy")
            require(strategy in setOf("smart", "cap") && result.getString("strategy") == strategy)
            clean.put("strategy", strategy)
            val target = context.optJSONObject("app")?.getString("package")
            if (target != null) {
                require(target.length <= 160 && packagePattern.matches(target))
                require(result.getString("scope") == "app" && result.getString("target") == target)
                clean.put("scope", "app").put("target", target)
                appTuning
            } else {
                require(result.getString("scope") == "device" && !result.has("target"))
                clean.put("scope", "device")
                if (strategy == "smart") smartTuning else fixedTuning
            }
        }
        require(changeSet.length() in 1..minOf(keys.size, 3))
        changeSet.keys().forEach { key -> counters.put(key, integer(changeSet, key, keys[key] ?: error("key"))) }
        return clean.put("changes", counters)
    }

    private fun operate(context: Context, op: Op, raw: String): JSONObject {
        var token = if (op.auth) Vault.read(context) else null
        if (op.auth && token == null) {
            return if (op == Op.LOGOUT) JSONObject().put("ok", true) else failure("UNAUTHORIZED")
        }
        val body = if (op.body) raw.toByteArray(Charsets.UTF_8) else null
        if (body != null && body.size !in 2..4096) return failure("BAD_REQUEST")
        val connection = URL(BASE + op.path).openConnection() as HttpsURLConnection
        try {
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.connectTimeout = 7000
            connection.readTimeout = if (op == Op.TUNE) 42000 else 10000
            connection.requestMethod = if (op.post) "POST" else "GET"
            connection.setRequestProperty("Accept", "application/json")
            if (token != null) connection.setRequestProperty("Authorization", "Bearer $token")
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", JSON)
                connection.setFixedLengthStreamingMode(body.size)
                connection.outputStream.use { it.write(body) }
            }
            val status = connection.responseCode
            if (status == 401 && op.auth) {
                Vault.clear(context)
                return if (op == Op.LOGOUT) JSONObject().put("ok", true) else failure("UNAUTHORIZED")
            }
            if (status in 300..399 || status == 404 || status == 502 || status == 504) {
                // A provider can legitimately return 502 with an API error code; distinguish it from nginx.
                if (status != 502 || connection.contentType?.startsWith("application/json", true) != true) {
                    return failure("SERVICE_UNAVAILABLE")
                }
            }
            if (connection.contentType?.substringBefore(';')?.trim()?.equals("application/json", true) != true) {
                return failure("SERVICE_UNAVAILABLE")
            }
            val data = readBounded(if (status in 200..299) connection.inputStream else connection.errorStream)
            if (status !in 200..299) {
                val code = data.optJSONObject("error")?.optString("code").orEmpty()
                val left = data.optJSONObject("quota")?.let(::quota)
                return failure(if (errorPattern.matches(code)) code else "SERVICE_UNAVAILABLE", left)
            }
            return when (op) {
                Op.REGISTER, Op.LOGIN -> {
                    val payload = identity(data)
                    token = data.getString("token")
                    require(sessionPattern.matches(token))
                    Vault.write(context, token)
                    payload.put("ok", true)
                }
                Op.ME -> identity(data).put("ok", true)
                Op.LOGOUT -> {
                    require(data.getBoolean("ok"))
                    Vault.clear(context)
                    JSONObject().put("ok", true)
                }
                Op.TUNE -> JSONObject().put("ok", true).put("recommendation", suggestion(data, JSONObject(raw)))
                    .put("quota", quota(data.getJSONObject("quota")))
            }
        } finally {
            connection.disconnect()
        }
    }

    private class VaultFailure : RuntimeException()

    /** Keep one independently revocable bearer in an Android Keystore-encrypted private preference. */
    private object Vault {
        private const val ALIAS = "socfreq.account.v1.aes"
        private const val STORAGE = "sf_account_v1"
        private const val FIELD = "session"
        private const val ENDPOINT = "session_endpoint"
        private const val TRANSFORM = "AES/GCM/NoPadding"
        private fun prefs(c: Context) = c.getSharedPreferences(STORAGE, Context.MODE_PRIVATE)

        private fun key(create: Boolean): SecretKey {
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
            if (!create) throw VaultFailure()
            val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            gen.init(KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256).build())
            return gen.generateKey()
        }

        fun read(c: Context): String? {
            val pref = prefs(c)
            val saved = pref.getString(FIELD, null) ?: return null
            if (pref.getString(ENDPOINT, null) != BASE) return null
            return try {
                val b = Base64.decode(saved, Base64.NO_WRAP)
                require(b.size == 71) // 12-byte IV + 43 ASCII bytes + 16-byte tag.
                val cipher = Cipher.getInstance(TRANSFORM)
                cipher.init(Cipher.DECRYPT_MODE, key(false), GCMParameterSpec(128, b, 0, 12))
                String(cipher.doFinal(b, 12, b.size - 12), Charsets.US_ASCII).also { require(sessionPattern.matches(it)) }
            } catch (_: Exception) {
                clear(c)
                null
            }
        }

        fun write(c: Context, value: String) {
            try {
                val cipher = Cipher.getInstance(TRANSFORM)
                cipher.init(Cipher.ENCRYPT_MODE, key(true))
                require(cipher.iv.size == 12)
                val bytes = cipher.iv + cipher.doFinal(value.toByteArray(Charsets.US_ASCII))
                if (!prefs(c).edit().putString(FIELD, Base64.encodeToString(bytes, Base64.NO_WRAP))
                        .putString(ENDPOINT, BASE).commit()) throw VaultFailure()
            } catch (_: Exception) { throw VaultFailure() }
        }

        fun clear(c: Context) {
            if (!prefs(c).edit().remove(FIELD).remove(ENDPOINT).commit()) throw VaultFailure()
        }
    }
}
