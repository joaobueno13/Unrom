package dev.unromfs.extractor

import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import kotlin.time.measureTime
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Speed of small files on this device; results go to logcat, tag UNROMFSBENCH. Only runs when asked:
 * adb shell am instrument -w -e bench 1 -e class dev.unromfs.extractor.BenchTest \
 *   dev.unromfs.extractor.test/androidx.test.runner.AndroidJUnitRunner
 */
@RunWith(AndroidJUnit4::class)
class BenchTest {
    @Test
    fun smallFiles() {
        assumeTrue(InstrumentationRegistry.getArguments().containsKey("bench"))
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        instrumentation.uiAutomation
            .executeShellCommand("appops set --uid ${context.packageName} MANAGE_EXTERNAL_STORAGE allow").close()
        Thread.sleep(1500)
        for ((name, parent) in listOf("app" to context.filesDir, "Download" to File("/storage/emulated/0/Download"))) {
            val dir = File(parent, "unromfs-bench")
            val renamed = File(parent, "unromfs-bench-2")
            dir.mkdirs()
            val create = measureTime { repeat(FILES) { File(dir, "$it.bin").writeBytes(ByteArray(5000)) } }
            val rename = measureTime { dir.renameTo(renamed) }
            val delete = measureTime { renamed.deleteRecursively() }
            Log.i("UNROMFSBENCH", "$name, $FILES files: create $create, rename $rename, delete $delete")
        }
    }

    private companion object {
        const val FILES = 1000
    }
}
