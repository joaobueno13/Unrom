package dev.unromfs.extractor

import androidx.test.platform.app.InstrumentationRegistry
import java.io.File

/** Synthetic inputs, written by the Rust test `write_android_fixtures`. */
fun asset(name: String): ByteArray =
    InstrumentationRegistry.getInstrumentation().context.assets.open(name).use { it.readBytes() }

fun freshDir(name: String) =
    File(InstrumentationRegistry.getInstrumentation().targetContext.filesDir, name).apply {
        deleteRecursively()
        mkdirs()
    }
