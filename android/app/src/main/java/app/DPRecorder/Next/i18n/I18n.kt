package app.DPRecorder.Next.i18n

import android.content.Context

/**
 * 轻量多语言：以简体中文原文为 key，按系统语言查表返回译文。
 *
 * 支持：简体中文（默认 / 原文）、English、日本語、繁體中文（zh-TW / zh-HK / zh-MO）、한국어。
 * 其他语言回落到 English。表里没有的条目回落原文，保证不会显示成空串或 key。
 *
 * `lang` 是普通状态变量（Tauri WebView 界面不依赖 Compose 重组）；
 * 系统语言变化时各 Activity 的 `onConfigurationChanged` 重新 [init] 即可。
 */
object I18n {
    /** "zh" / "en" / "ja" / "tw" / "ko" */
    @Volatile
    var lang: String = "zh"
        private set

    fun init(context: Context) {
        val cfg = context.resources.configuration
        val loc = cfg.locales.takeIf { !it.isEmpty }?.get(0) ?: java.util.Locale.getDefault()
        lang = resolve(loc.language ?: "", loc.country ?: "", loc.script?.toString() ?: "")
    }

    /** 仅调试用：直接指定语言代码（"zh" / "en" / "ja" / "tw" / "ko"）。 */
    fun switchTo(code: String) {
        lang = code
    }

    private fun resolve(language: String, country: String, script: String): String = when (language.lowercase()) {
        "zh" -> if (
            country.uppercase() in setOf("TW", "HK", "MO") || script.equals("Hant", ignoreCase = true)
        ) "tw" else "zh"
        "en" -> "en"
        "ja" -> "ja"
        "ko" -> "ko"
        else -> "en"
    }
}

/** 取译文并填充 `{0}` `{1}` 占位符。 */
fun tr(zh: String, vararg args: Any?): String {
    val table = when (I18n.lang) {
        "en" -> EnStrings
        "ja" -> JaStrings
        "tw" -> TwStrings
        "ko" -> KoStrings
        else -> null
    }
    val s = table?.get(zh) ?: zh
    return if (args.isEmpty()) s else fill(s, args)
}

private fun fill(template: String, args: Array<out Any?>): String {
    if (!template.contains('{')) return template
    val sb = StringBuilder(template.length + 16)
    var i = 0
    while (i < template.length) {
        val c = template[i]
        if (c == '{') {
            val end = template.indexOf('}', i + 1)
            if (end > i + 1) {
                val idx = template.substring(i + 1, end).toIntOrNull()
                if (idx != null && idx in args.indices) {
                    sb.append(args[idx]?.toString() ?: "")
                    i = end + 1
                    continue
                }
            }
        }
        sb.append(c)
        i++
    }
    return sb.toString()
}
