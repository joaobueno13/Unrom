package dev.unrom.extractor

/** Built by jni/src/lib.rs; keep names and signatures in step with it. */
class Summary(
    val files: Long,
    val bytes: Long,
    /** The ROM also holds an update that was not asked for. */
    val bundledUpdate: Boolean,
    /** Output paths that appeared more than once; the last one was kept. */
    val overwritten: Array<String>,
    /** Milliseconds before extracting: opening, decompressing solid files, checking hashes. */
    val prepareMs: Long = 0,
    /** Milliseconds in each step; reading and writing overlap. */
    val readMs: Long = 0,
    val decodeMs: Long = 0,
    val writeMs: Long = 0,
    val createMs: Long = 0,
)

/** A game found by [Native.scan]. The files are full paths. */
class Game(
    val name: String?,
    /** A JPEG, as it came in the file. */
    val icon: ByteArray?,
    val rom: String?,
    /** May be the same file as [rom]. */
    val update: String?,
    val updateVersion: Long,
    val dlcs: Array<String>,
)

class Scan(
    val games: Array<Game>,
    /** Files that could not be read, each with the reason. */
    val failed: Array<String>,
)

/** A first-level folder of a RomFS. */
class Folder(val name: String, val size: Long)

/** Name of the [Folder] that stands for the files outside any folder. */
const val ROOT_FILES = "."

object Native {
    init {
        System.loadLibrary("unrom")
    }

    /** Language of the messages in the exceptions: English or Portuguese. */
    @JvmStatic
    external fun setEnglish(on: Boolean)

    /** Throws [java.io.IOException] if the keys are malformed or cannot open any ROM. */
    @JvmStatic
    external fun checkKeys(prod: String, title: String?)

    /**
     * Looks for games in [path]: a file, or a folder and its direct subfolders.
     * Throws [java.io.IOException] if the keys or the folder cannot be read.
     */
    @JvmStatic
    external fun scan(path: String, prod: String, title: String?): Scan

    /**
     * Blocks until done. [fds] are the ROM, the update if [hasUpdate], then the DLCs; they are always
     * closed. Throws [java.io.IOException], or [java.util.concurrent.CancellationException] after [cancel].
     */
    @JvmStatic
    external fun extract(
        fds: IntArray,
        names: Array<String>,
        hasUpdate: Boolean,
        prod: String,
        title: String?,
        out: String,
        mergeDlc: Boolean,
        exefs: Boolean,
        romfs: Boolean,
        /** First-level folders of the RomFS to extract; empty means all. */
        folders: Array<String>,
        verify: Boolean,
    ): Summary

    /** What [extract] could be told to pick; the arguments are the same. */
    @JvmStatic
    external fun folders(fds: IntArray, names: Array<String>, hasUpdate: Boolean, prod: String, title: String?): Array<Folder>

    /** Bytes written and total; the total is 0 while the inputs are being checked. */
    @JvmStatic
    external fun progress(): LongArray

    /** Stops the running extraction; does nothing to a later one. */
    @JvmStatic
    external fun cancel()
}
