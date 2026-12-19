package dev.ersa.extractor

import java.io.File

/** Internal storage, an SD card or a USB drive. */
data class Volume(val name: String, val dir: File)

data class Entry(val file: File, val isDir: Boolean, val size: Long)

/** Folders first, then every file whatever its type; null if the folder cannot be read. */
fun listFolder(dir: File): List<Entry>? = dir.listFiles()
    ?.map { Entry(it, it.isDirectory, it.length()) }
    ?.sortedWith(compareBy<Entry> { !it.isDir }.thenBy(String.CASE_INSENSITIVE_ORDER) { it.file.name })

/** Where "up" leads from [dir]; null means the list of volumes. */
fun parentFolder(dir: File, volumes: List<Volume>): File? =
    if (volumes.any { it.dir == dir }) null else dir.parentFile
