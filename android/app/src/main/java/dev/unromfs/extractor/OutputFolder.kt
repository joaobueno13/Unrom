package dev.unromfs.extractor

private val VOLUME = Regex("[0-9A-F]{4}-[0-9A-F]{4}")

/**
 * Real path of a folder picked with the system's tree picker, or null if it is not on the internal
 * storage ([primary] is its root) or an SD card.
 */
fun outputPath(authority: String?, documentId: String, primary: String): String? {
    if (authority != "com.android.externalstorage.documents" || ':' !in documentId) return null
    val volume = documentId.substringBefore(':')
    val path = documentId.substringAfter(':')
    if (path.split('/').any { it == ".." }) return null
    val root = when {
        volume == "primary" -> primary
        VOLUME.matches(volume) -> "/storage/$volume"
        else -> return null
    }
    return "$root/$path".trimEnd('/')
}
