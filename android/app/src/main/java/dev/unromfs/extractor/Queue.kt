package dev.unromfs.extractor

private val FORBIDDEN = Regex("""[\\/:*?"<>|\p{Cntrl}\s]+""")

/** Folder for each of these games, from their titles: valid on an SD card and never repeated. */
fun queueFolders(titles: List<String>): List<String> {
    val used = mutableSetOf<String>()
    return titles.map { title ->
        // 60 characters fit in a file name whatever the alphabet; it cannot end in a dot there.
        val cut = title.replace(FORBIDDEN, " ").take(60).run { if (isNotEmpty() && last().isHighSurrogate()) dropLast(1) else this }
        val name = cut.trim(' ', '.').ifEmpty { "jogo" }
        generateSequence(1) { it + 1 }.map { if (it == 1) name else "$name ($it)" }.first { used.add(it.lowercase()) }
    }
}
