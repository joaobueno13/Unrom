package dev.unrom.extractor

import android.content.res.Resources
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream

private const val MAX_SIZE = 4 shl 20

/** The user's keys, kept as private files in [dir]. Nothing invalid is ever stored. */
class KeyStore(val dir: File, private val resources: Resources) {
    val prod: String? get() = read("prod.keys")
    val title: String? get() = read("title.keys")

    fun importProd(input: InputStream) {
        val text = readText(input)
        Native.checkKeys(text, null)
        write("prod.keys", text)
    }

    fun importTitle(input: InputStream) {
        val text = readText(input)
        Native.checkKeys(prod ?: throw IOException(resources.getString(R.string.missing_prod_keys)), text)
        write("title.keys", text)
    }

    fun removeTitle() {
        File(dir, "title.keys").delete()
    }

    private fun read(name: String) = File(dir, name).takeIf { it.exists() }?.readText()

    private fun write(name: String, text: String) {
        val new = File(dir, "$name.new")
        new.writeText(text)
        if (!new.renameTo(File(dir, name))) throw IOException(resources.getString(R.string.keys_not_saved))
    }

    private fun readText(input: InputStream): String {
        val bytes = ByteArrayOutputStream()
        val buffer = ByteArray(64 * 1024)
        while (true) {
            val n = input.read(buffer)
            if (n < 0) break
            bytes.write(buffer, 0, n)
            if (bytes.size() > MAX_SIZE) throw IOException(resources.getString(R.string.keys_too_big))
        }
        return bytes.toString("UTF-8").removePrefix("\uFEFF")
    }
}
