package dev.unromfs.extractor

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class FolderTest {
    @get:Rule
    val dir = TemporaryFolder()

    @Test
    fun listsFoldersFirstAndEveryFile() {
        for (name in listOf("b.NSP", "a.xci", "notas.txt", ".oculto")) dir.newFile(name).writeText("12345")
        dir.newFolder("Zelda")
        dir.newFolder("jogos")
        val entries = listFolder(dir.root)!!
        assertEquals(listOf("jogos", "Zelda", ".oculto", "a.xci", "b.NSP", "notas.txt"), entries.map { it.file.name })
        assertEquals(listOf(true, true, false, false, false, false), entries.map { it.isDir })
        assertEquals(5L, entries.last().size)
    }

    @Test
    fun unreadableFolderIsNotAnEmptyOne() {
        assertNull(listFolder(File(dir.root, "sumiu")))
        assertEquals(emptyList<Entry>(), listFolder(dir.root))
    }

    @Test
    fun upStopsAtTheVolume() {
        val root = File("/storage/emulated/0")
        val volumes = listOf(Volume("Interna", root), Volume("SD", File("/storage/1A2B-3C4D")))
        assertEquals(root, parentFolder(File(root, "Download"), volumes))
        assertNull(parentFolder(root, volumes))
        assertNull(parentFolder(File("/storage/9F9F-9F9F/jogos"), volumes)) // card removed
    }
}
