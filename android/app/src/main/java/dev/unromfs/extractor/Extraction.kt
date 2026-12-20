package dev.unromfs.extractor

import android.net.Uri
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

data class Request(
    val rom: Uri,
    val update: Uri?,
    val dlcs: List<Uri>,
    val out: String,
    val mergeDlc: Boolean,
    val options: Options = Options(),
    /** Shown when there are several. */
    val title: String = "",
)

data class Options(
    val exefs: Boolean = true,
    val romfs: Boolean = true,
    /** Names of [Folder]s; empty means all. */
    val folders: Set<String> = emptySet(),
    /** Check the files against their hashes first. */
    val verify: Boolean = false,
)

sealed interface State {
    val active: Boolean get() = false

    data object Idle : State

    data object Checking : State {
        override val active get() = true
    }

    /** [game] says which one it is, when there are several. */
    data class Running(val done: Long, val total: Long, val bytesPerSecond: Long, val game: String? = null) : State {
        override val active get() = true
    }

    /** Asked to stop; deleting what was written can take a while. */
    data object Cancelling : State {
        override val active get() = true
    }

    data class Done(val summary: Summary, val millis: Long) : State

    /** The end of several games; each one may have worked or not. [stopped] says why some are missing. */
    data class QueueDone(val results: List<Result>, val total: Int, val stopped: String? = null) : State

    data object Cancelled : State

    data class Failed(val message: String) : State
}

/** [error] is null if it worked. */
data class Result(val title: String, val error: String?)

/** The one extraction of this process. The service drives it; the screen only watches. */
object Extraction {
    private val mutableState = MutableStateFlow<State>(State.Idle)
    val state: StateFlow<State> = mutableState.asStateFlow()

    /** One after the other. */
    internal var requests: List<Request> = emptyList()
        private set

    @Volatile
    internal var cancelRequested = false
        private set

    /** Reserves the process for [new]; false if an extraction is already going. */
    @Synchronized
    internal fun begin(new: List<Request>): Boolean {
        if (state.value.active) return false
        requests = new
        cancelRequested = false
        mutableState.value = State.Checking
        return true
    }

    /** Progress is dropped once cancelling. */
    @Synchronized
    internal fun publish(new: State) {
        if (state.value.active && !(cancelRequested && new.active)) mutableState.value = new
    }

    @Synchronized
    fun cancel() {
        if (!state.value.active) return
        cancelRequested = true
        mutableState.value = State.Cancelling
        Native.cancel()
    }
}
