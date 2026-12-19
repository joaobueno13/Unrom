package dev.ersa.extractor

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
)

sealed interface State {
    val active: Boolean get() = false

    data object Idle : State

    data object Checking : State {
        override val active get() = true
    }

    data class Running(val done: Long, val total: Long, val bytesPerSecond: Long) : State {
        override val active get() = true
    }

    data class Done(val summary: Summary, val millis: Long) : State

    data object Cancelled : State

    data class Failed(val message: String) : State
}

/** The one extraction of this process. The service drives it; the screen only watches. */
object Extraction {
    private val mutableState = MutableStateFlow<State>(State.Idle)
    val state: StateFlow<State> = mutableState.asStateFlow()

    internal var request: Request? = null
        private set

    @Volatile
    internal var cancelRequested = false
        private set

    /** Reserves the process for [new]; false if an extraction is already going. */
    @Synchronized
    internal fun begin(new: Request): Boolean {
        if (state.value.active) return false
        request = new
        cancelRequested = false
        mutableState.value = State.Checking
        return true
    }

    @Synchronized
    internal fun publish(new: State) {
        if (state.value.active) mutableState.value = new
    }

    fun cancel() {
        cancelRequested = true
        Native.cancel()
    }
}
