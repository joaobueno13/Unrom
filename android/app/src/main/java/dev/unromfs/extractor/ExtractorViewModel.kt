package dev.unromfs.extractor

import android.app.Application
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.io.File
import java.io.IOException
import java.io.InputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

private const val MAX_FAILED = 5

data class Picked(val uri: Uri, val name: String)

data class Selection(
    /** For the name and the icon only; what is extracted is below. */
    val game: Game? = null,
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
    val scanning: Boolean = false,
    /** The scanned folder has several; the user picks one. */
    val games: List<Game> = emptyList(),
)

/** The scanned game as a selection; the output and the merge option stay. */
fun Selection.with(game: Game, picked: (String) -> Picked): Selection = copy(
    game = game,
    rom = game.rom?.let(picked),
    update = game.update?.let(picked),
    dlcs = sortDlcs(game.dlcs.map(picked)),
)

fun canExtract(hasProd: Boolean, s: Selection, state: State): Boolean =
    hasProd && s.rom != null && s.out != null && !state.active

/** They come in the order they were tapped, and when merging the last DLC wins. */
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
                val input = try {
                    app.contentResolver.openInputStream(uri)
                } catch (_: Exception) { // providers throw all sorts of things, with the user's folders in the message
                    null
                }
                (input ?: throw IOException(app.getString(R.string.cannot_open, app.displayName(uri)))).use(import)
                null
            } catch (e: Exception) {
                e.message ?: app.getString(R.string.internal_error)
            }
            refreshKeys(error)
            val s = local.value.selection
            if (s.game == null) s.rom?.let(::describe) // chosen before the keys
        }
    }

    private fun refreshKeys(error: String?) =
        local.update { it.copy(hasProd = keys.prod != null, hasTitle = keys.title != null, error = error) }

    /** Finds the files of a game by itself. */
    fun pickFolder(dir: File) {
        local.update { it.copy(scanning = true, error = null) }
        viewModelScope.launch(Dispatchers.IO) {
            val found = try {
                scan(dir.path)
            } catch (e: IOException) {
                local.update { it.copy(scanning = false, error = e.message ?: app.getString(R.string.internal_error)) }
                return@launch
            }
            val failed = found.failed.take(MAX_FAILED).joinToString("\n").ifEmpty { null }
            val error = if (found.games.isEmpty()) listOfNotNull(app.getString(R.string.no_games), failed).joinToString("\n") else failed
            val only = found.games.singleOrNull { it.rom != null }
            local.update {
                it.copy(
                    scanning = false,
                    error = error,
                    games = if (only == null) found.games.toList() else emptyList(),
                    selection = if (only == null) it.selection else it.selection.with(only, ::pickedFile),
                )
            }
        }
    }

    fun pickGame(game: Game) = local.update { it.copy(games = emptyList(), selection = it.selection.with(game, ::pickedFile)) }

    fun closeGames() = local.update { it.copy(games = emptyList()) }

    private fun pickedFile(path: String) = File(path).let { Picked(Uri.fromFile(it), it.name) }

    private fun scan(path: String): Scan =
        Native.scan(path, keys.prod ?: throw IOException(app.getString(R.string.missing_prod_keys)), keys.title)

    /** Name and icon of a ROM picked by hand. Only for show, so failing is not an error. */
    private fun describe(rom: Picked) {
        val path = rom.uri.path ?: return
        val game = try {
            scan(path).games.firstOrNull { it.rom == path }
        } catch (_: IOException) {
            null
        }
        // Another one may have been picked meanwhile.
        local.update { if (it.selection.rom == rom) it.copy(selection = it.selection.copy(game = game)) else it }
    }

    fun pickRom(uri: Uri) {
        viewModelScope.launch(Dispatchers.IO) {
            val rom = Picked(uri, app.displayName(uri))
            select { copy(rom = rom, game = null) }
            describe(rom)
        }
    }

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
