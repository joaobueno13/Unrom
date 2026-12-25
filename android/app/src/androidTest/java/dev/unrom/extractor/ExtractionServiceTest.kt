package dev.unrom.extractor

import android.net.Uri
import android.system.ErrnoException
import android.system.Os
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ExtractionServiceTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val dir = freshDir("service-test")
    private val out = File(dir, "out")

    private fun input(name: String, asset: String = name) =
        Uri.fromFile(File(dir, name).apply { writeBytes(asset(asset)) })

    private fun request(dlcs: List<Uri> = emptyList(), merge: Boolean = false) =
        Request(input("base.bin"), null, dlcs, out.path, merge)

    private fun finish(): State = runBlocking {
        withTimeout(30_000) { Extraction.state.first { !it.active } }
    }

    @Before
    fun keys() = KeyStore(context.filesDir, context.resources).importProd(asset("keys.txt").inputStream())

    @After
    fun idle() {
        finish()
        File(context.filesDir, "prod.keys").delete()
    }

    @Test
    fun runsToDone() {
        val request = request(listOf(input("dlc.bin")), merge = true).copy(update = input("update.bin"))
        assertTrue(ExtractionService.start(context, request))
        val done = finish()
        assertTrue("$done", done is State.Done)
        assertEquals(listOf("romfs/sub/b.txt"), (done as State.Done).summary.overwritten.toList())
        assertEquals("BBBB", File(out, "romfs/a.bin").readText())
    }

    @Test
    fun queueGoesOnAfterAFailure() {
        val bad = request().copy(rom = input("ruim.nsp", "keys.txt"), title = "Ruim")
        val good = request().copy(out = File(dir, "out2").path, title = "Bom")
        assertTrue(ExtractionService.start(context, bad, good))
        val end = finish() as State.QueueDone
        assertEquals(listOf("Ruim", "Bom"), end.results.map { it.title })
        assertTrue(end.results[0].error!!, "ruim.nsp" in end.results[0].error!!)
        assertEquals(null, end.results[1].error)
        assertEquals("AAAA", File(dir, "out2/romfs/a.bin").readText())
    }

    @Test
    fun cancelledQueueKeepsWhatWasDone() {
        val many = List(300) { input("dlc.bin") }
        val slow = request(many, merge = true).copy(out = File(dir, "out2").path, title = "Dois")
        ExtractionService.start(context, request().copy(title = "Um"), slow)
        runBlocking { withTimeout(30_000) { while (!File(out, "romfs").exists()) kotlinx.coroutines.delay(1) } }
        Extraction.cancel()
        val end = finish() as State.QueueDone
        assertEquals("Um", end.results.first().title)
        assertEquals(end.results.size < 2, end.stopped != null)
    }

    @Test
    fun cancelEndsCancelled() {
        val many = List(300) { input("dlc.bin") }
        ExtractionService.start(context, request(many, merge = true))
        Extraction.cancel()
        assertEquals(State.Cancelling, Extraction.state.value)
        assertEquals(State.Cancelled, finish())
        assertFalse(File(out, "romfs").exists())
    }

    @Test
    fun missingInputIsNamedAndNothingLeaks() {
        val missing = Uri.fromFile(File(dir, "sumiu.nsp"))
        ExtractionService.start(context, request(listOf(missing)))
        val failed = finish()
        assertTrue("$failed", failed is State.Failed && failed.message.contains("sumiu.nsp"))
        val base = File(dir, "base.bin").canonicalPath
        val open = File("/proc/self/fd").list()!!.mapNotNull {
            try { Os.readlink("/proc/self/fd/$it") } catch (_: ErrnoException) { null }
        }
        assertFalse(base in open)
    }

    @Test
    fun canStartAgainRightAfterFinishing() {
        repeat(20) {
            out.deleteRecursively()
            assertTrue(ExtractionService.start(context, request()))
            val done = finish()
            assertTrue("$done", done is State.Done)
        }
    }

    @Test
    fun secondStartIsIgnored() {
        val many = List(300) { input("dlc.bin") }
        assertTrue(ExtractionService.start(context, request(many, merge = true)))
        assertFalse(ExtractionService.start(context, request()))
        Extraction.cancel()
        finish()
    }
}
