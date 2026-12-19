package dev.ersa.extractor

import android.os.ParcelFileDescriptor
import android.system.ErrnoException
import android.system.Os
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.io.IOException
import java.util.concurrent.CancellationException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class NativeTest {
    private val dir = File(InstrumentationRegistry.getInstrumentation().targetContext.filesDir, "native-test")
    private val out = File(dir, "out")
    private val keys = String(asset("keys.txt"))

    private fun asset(name: String) =
        InstrumentationRegistry.getInstrumentation().context.assets.open(name).use { it.readBytes() }

    private fun input(name: String, bytes: ByteArray = asset(name)) =
        File(dir, name).apply { writeBytes(bytes) }

    private fun open(file: File) =
        ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY).detachFd()

    private fun extract(files: List<File>, update: Boolean = false, merge: Boolean = false, prod: String = keys) =
        Native.extract(
            files.map(::open).toIntArray(), files.map { it.name }.toTypedArray(), update, prod, null, out.path, merge,
        )

    private fun text(path: String) = File(out, path).readText()

    @Before
    fun clean() {
        dir.deleteRecursively()
        dir.mkdirs()
    }

    @Test
    fun extractsModeA() {
        val s = extract(listOf(input("base.bin"), input("update.bin"), input("dlc.bin")), update = true)
        assertEquals("NEWCODE!", text("exefs/main"))
        assertEquals("BBBB", text("romfs/a.bin"))
        assertEquals("hello world", text("romfs/sub/b.txt"))
        assertEquals("AAAA", text("dlc/0100000000002001/romfs/one.bin"))
        assertEquals(6L, s.files)
        assertEquals(0, s.overwritten.size)
        assertFalse(s.bundledUpdate)
        assertEquals(listOf(s.bytes, s.bytes), Native.progress().toList())
    }

    @Test
    fun extractsModeC() {
        val s = extract(listOf(input("base.bin"), input("dlc.bin")), merge = true)
        assertEquals("AAAA", text("romfs/a.bin"))
        assertEquals("AAAA", text("romfs/one.bin"))
        assertEquals("HELLO WORLD", text("romfs/sub/b.txt"))
        assertEquals(listOf("romfs/sub/b.txt"), s.overwritten.toList())
        assertEquals(setOf("exefs", "romfs"), out.list()!!.toSet())
    }

    @Test
    fun cancelThrowsCancellation() {
        val stop = AtomicBoolean()
        val started = CountDownLatch(1)
        val canceller = thread {
            while (!stop.get()) {
                Native.cancel()
                started.countDown()
            }
        }
        // Enough files for the run to still be going when the other thread gets the CPU.
        val files = listOf(input("base.bin")) + List(100) { input("dlc.bin") }
        try {
            started.await()
            assertThrows(CancellationException::class.java) { extract(files, merge = true) }
        } finally {
            stop.set(true)
            canceller.join()
        }
        assertEquals(0, out.list()!!.size)
        extract(listOf(input("base.bin"))) // an old cancel does not affect the next run
    }

    @Test
    fun corruptFileIsIOException() {
        val bad = asset("base.bin").copyOf(2000)
        val e = assertThrows(IOException::class.java) { extract(listOf(input("ruim.nsp", bad))) }
        assertTrue(e.message!!, e.message!!.startsWith("ruim.nsp: "))
    }

    @Test
    fun invalidKeysAreIOException() {
        Native.checkKeys(keys, null)
        val titleAsProd = "01".repeat(16) + " = " + "02".repeat(16)
        for (prod in listOf("", "lixo", titleAsProd)) {
            assertThrows(IOException::class.java) { Native.checkKeys(prod, null) }
        }
        val e = assertThrows(IOException::class.java) { Native.checkKeys(keys, "segredo = segredo") }
        assertFalse(e.message!!, e.message!!.contains("segredo"))
    }

    @Test
    fun fdsAreClosedAfterFailure() {
        val files = listOf(input("base.bin"), input("dlc.bin"))
        val fds = files.map(::open)
        assertThrows(IOException::class.java) {
            Native.extract(fds.toIntArray(), files.map { it.name }.toTypedArray(), false, "lixo", null, out.path, false)
        }
        fds.zip(files).forEach { (fd, file) ->
            val target = try { Os.readlink("/proc/self/fd/$fd") } catch (_: ErrnoException) { null }
            assertNotEquals(file.canonicalPath, target)
        }
    }
}
