package dev.unrom.extractor

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class KeyStoreTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val store = KeyStore(freshDir("keystore-test"), context.resources)
    private val prod = String(asset("keys.txt"))
    private val title = "01".repeat(16) + " = " + "02".repeat(16)

    @Test
    fun titleIsOptional() {
        assertNull(store.prod)
        store.importProd(prod.byteInputStream())
        assertEquals(prod, KeyStore(store.dir, context.resources).prod)
        assertNull(store.title)
        store.importTitle(title.byteInputStream())
        assertEquals(title, store.title)
        store.removeTitle()
        assertNull(store.title)
        assertEquals(prod, store.prod)
    }

    @Test
    fun invalidKeysKeepPreviousCopy() {
        store.importProd(prod.byteInputStream())
        store.importTitle(title.byteInputStream())
        assertThrows(IOException::class.java) { store.importProd(title.byteInputStream()) }
        assertThrows(IOException::class.java) { store.importProd(byteArrayOf(0, -1, 7).inputStream()) }
        assertThrows(IOException::class.java) { store.importTitle(prod.byteInputStream()) }
        assertEquals(prod, store.prod)
        assertEquals(title, store.title)
    }

    @Test
    fun keyFileOverLimitIsRejected() {
        val limit = 4 shl 20
        val comment = ";".repeat(limit - prod.length - 1) + "\n"
        store.importProd((comment + prod).byteInputStream())
        val e = assertThrows(IOException::class.java) { store.importProd((";$comment$prod").byteInputStream()) }
        assertEquals(context.getString(R.string.keys_too_big), e.message)
    }
}
