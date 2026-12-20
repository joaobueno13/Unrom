package dev.unromfs.extractor

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class QueueTest {
    @Test
    fun namesAreValidFolders() {
        val titles = listOf("Jogo: A \"B\" / C", "  ..  ", "?", "Pokémon™ 2.", "a\\..\\b")
        assertEquals(listOf("Jogo A B C", "jogo", "jogo (2)", "Pokémon™ 2", "a .. b"), queueFolders(titles))
    }

    @Test
    fun repeatedNamesGetNumbers() {
        assertEquals(listOf("Jogo", "JOGO (2)", "Jogo (2) (2)", "Jogo (3)"), queueFolders(listOf("Jogo", "JOGO", "Jogo (2)", "Jogo")))
    }

    @Test
    fun cuttingDoesNotSplitAnEmoji() {
        assertEquals("a".repeat(59), queueFolders(listOf("a".repeat(59) + "😀")).single())
    }

    @Test
    fun longNamesAreCut() {
        val (one, two) = queueFolders(List(2) { "漢".repeat(300) })
        assertTrue(one != two && listOf(one, two).all { it.toByteArray().size <= 255 })
    }
}
