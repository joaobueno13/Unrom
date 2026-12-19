package dev.unromfs.extractor

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class OutputFolderTest {
    private val storage = "com.android.externalstorage.documents"

    private fun path(id: String, authority: String? = storage) = outputPath(authority, id, "/storage/emulated/0")

    @Test
    fun internalStorageAndSdCard() {
        assertEquals("/storage/emulated/0/Download/x", path("primary:Download/x"))
        assertEquals("/storage/1A2B-3C4D/jogos/é aqui", path("1A2B-3C4D:jogos/é aqui"))
    }

    @Test
    fun anythingElseIsUnsupported() {
        assertNull(path("primary:x", authority = "com.google.android.apps.docs.storage"))
        assertNull(path("primary:x", authority = null))
        assertNull(path("home:x"))
        assertNull(path("semdoispontos"))
        assertNull(path("primary:a/../../b"))
        assertNull(path("../x:y"))
    }
}
