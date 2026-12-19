package dev.unromfs.extractor

import java.io.File
import java.io.IOException

/** Exists only while an extraction runs, so finding it on start means the last one was killed. */
class RunMarker(dir: File) {
    private val file = File(dir, "running")

    fun set(out: String) = try {
        file.writeText(out)
    } catch (_: IOException) { // only a warning would be lost
    }

    fun clear() {
        file.delete()
    }

    /** Output folder of the interrupted extraction, reported only once. */
    fun take(): String? = try {
        file.takeIf { it.exists() }?.readText()
    } catch (_: IOException) {
        null
    } finally {
        clear()
    }
}
