package dev.unromfs.extractor

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class RunMarkerTest {
    @get:Rule
    val dir = TemporaryFolder()

    private fun marker() = RunMarker(dir.root)

    @Test
    fun takeReturnsTheFolderOnce() {
        assertNull(marker().take())
        marker().set("/storage/emulated/0/Download/ação")
        assertEquals("/storage/emulated/0/Download/ação", marker().take())
        assertNull(marker().take())
    }

    @Test
    fun clearedMarkerIsNotReported() {
        marker().set("/a")
        assertEquals(1, dir.root.list()!!.size)
        marker().clear()
        assertNull(marker().take())
        assertEquals(0, dir.root.list()!!.size)
    }

    @Test
    fun unwritableFolderDoesNotStopTheExtraction() {
        RunMarker(File(dir.root, "missing")).set("/a")
    }
}
