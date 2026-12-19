package dev.ersa.extractor

import android.app.Application
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.io.InputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class Picked(val uri: Uri, val name: String)

data class Selection(
    val rom: Picked? = null,
    val update: Picked? = null,
    val dlcs: List<Picked> = emptyList(),
    val out: String? = null,
    val mergeDlc: Boolean = false,
)

/** Everything the screen shows. */
data class Ui(
    val hasProd: Boolean,
    val hasTitle: Boolean,
    val selection: Selection,
    val state: State,
    val error: String?,
)

fun canExtract(hasProd: Boolean, s: Selection, state: State): Boolean =
    hasProd && s.rom != null && s.out != null && !state.active

/** The system picker returns files in no useful order, and when merging the last DLC wins. */
fun sortDlcs(dlcs: List<Picked>): List<Picked> = dlcs.sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.name })

class ExtractorViewModel(private val app: Application) : AndroidViewModel(app) {
    private val keys = KeyStore(app.filesDir)

    /** Once per run of the app: the permission dialog itself pauses and resumes the activity. */
    var askedNotifications = false

    private val local = MutableStateFlow(
        Ui(keys.prod != null, keys.title != null, Selection(), Extraction.state.value, interruption()),
    )

    val ui: StateFlow<Ui> = combine(local, Extraction.state) { ui, state -> ui.copy(state = state) }
        .stateIn(viewModelScope, SharingStarted.Eagerly, local.value)

    /** Tells about a run that died with the process. While one is going, the marker is its own. */
    private fun interruption(): String? {
        if (Extraction.state.value.active) return null
        return RunMarker(app.filesDir).take()?.let { app.getString(R.string.interrupted, it) }
    }

    fun importProd(uri: Uri) = importKeys(uri, keys::importProd)

    fun importTitle(uri: Uri) = importKeys(uri, keys::importTitle)

    fun removeTitle() {
        keys.removeTitle()
        refreshKeys(null)
    }

    private fun importKeys(uri: Uri, import: (InputStream) -> Unit) {
        viewModelScope.launch(Dispatchers.IO) {
            val error = try {
                app.contentResolver.openInputStream(uri)?.use(import)
                    ?: throw java.io.IOException(app.getString(R.string.cannot_open, app.displayName(uri)))
                null
            } catch (e: Exception) { // providers throw all sorts of things
                e.message ?: app.getString(R.string.internal_error)
            }
            refreshKeys(error)
        }
    }

    private fun refreshKeys(error: String?) =
        local.update { it.copy(hasProd = keys.prod != null, hasTitle = keys.title != null, error = error) }

    fun pickRom(uri: Uri) = pick(listOf(uri)) { copy(rom = it.first()) }

    fun pickUpdate(uri: Uri) = pick(listOf(uri)) { copy(update = it.first()) }

    fun clearUpdate() = select { copy(update = null) }

    fun pickDlcs(uris: List<Uri>) = pick(uris) { copy(dlcs = sortDlcs(it)) }

    fun clearDlcs() = select { copy(dlcs = emptyList()) }

    fun setMergeDlc(merge: Boolean) = select { copy(mergeDlc = merge) }

    fun pickOut(tree: Uri) {
        val primary = Environment.getExternalStorageDirectory().path
        val path = outputPath(tree.authority, DocumentsContract.getTreeDocumentId(tree), primary)
        if (path == null) {
            local.update { it.copy(error = app.getString(R.string.unsupported_folder)) }
        } else {
            select { copy(out = path) }
        }
    }

    /** Asking a provider for names can be slow, so it is done off the main thread. */
    private fun pick(uris: List<Uri>, change: Selection.(List<Picked>) -> Selection) {
        viewModelScope.launch(Dispatchers.IO) {
            val picked = uris.map { Picked(it, app.displayName(it)) }
            select { change(picked) }
        }
    }

    private fun select(change: Selection.() -> Selection) =
        local.update { it.copy(selection = it.selection.change(), error = null) }

    fun extract() {
        val s = local.value.selection
        val rom = s.rom ?: return
        val out = s.out ?: return
        local.update { it.copy(error = null) }
        ExtractionService.start(app, Request(rom.uri, s.update?.uri, s.dlcs.map { it.uri }, out, s.mergeDlc))
    }
}
