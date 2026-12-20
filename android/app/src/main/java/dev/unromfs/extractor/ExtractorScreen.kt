package dev.unromfs.extractor

import android.graphics.BitmapFactory
import android.text.format.Formatter
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

private const val MAX_LISTED = 20

/** The console's icons have 256; more than this is not an icon. */
private const val MAX_ICON_SIDE = 1024

/** What the screen can ask for; the defaults do nothing, for tests. */
class Actions(
    val hasStorageAccess: () -> Boolean = { true },
    val openStorageSettings: () -> Unit = {},
    val pickProd: () -> Unit = {},
    val pickTitle: () -> Unit = {},
    val removeTitle: () -> Unit = {},
    val pickFolder: () -> Unit = {},
    val pickGames: (List<Game>) -> Unit = {},
    val clearQueue: () -> Unit = {},
    val listFolders: () -> Unit = {},
    val pickFolders: (Set<String>) -> Unit = {},
    val closeFolders: () -> Unit = {},
    val setOptions: (Options) -> Unit = {},
    val closeGames: () -> Unit = {},
    val pickRom: () -> Unit = {},
    val pickUpdate: () -> Unit = {},
    val clearUpdate: () -> Unit = {},
    val pickDlcs: () -> Unit = {},
    val clearDlcs: () -> Unit = {},
    val pickOut: () -> Unit = {},
    val setMergeDlc: (Boolean) -> Unit = {},
    val extract: () -> Unit = {},
    val cancel: () -> Unit = {},
)

@Composable
fun ExtractorScreen(ui: Ui, actions: Actions) {
    // Asked before anything is chosen: the system may restart the app when the access changes.
    var askAccess by rememberSaveable { mutableStateOf(!actions.hasStorageAccess()) }
    val s = ui.selection
    val running = ui.state.active
    val idle = !running && ui.busy == null
    fun withAccess(action: () -> Unit) = { if (actions.hasStorageAccess()) action() else askAccess = true }

    Scaffold { insets ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(insets)
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.app_name),
                Modifier.semantics { heading() },
                style = MaterialTheme.typography.headlineMedium,
            )
            val saved = stringResource(R.string.key_saved)
            Choice(
                "prod", stringResource(R.string.prod_keys),
                if (ui.hasProd) saved else stringResource(R.string.key_required), idle, actions.pickProd,
            )
            Choice(
                "title", stringResource(R.string.title_keys),
                if (ui.hasTitle) saved else stringResource(R.string.optional), idle && ui.hasProd, actions.pickTitle,
                actions.removeTitle.takeIf { ui.hasTitle },
            )
            Choice(
                "folder", stringResource(R.string.game_folder),
                stringResource(if (ui.hasProd) R.string.game_folder_hint else R.string.missing_prod_keys),
                idle && ui.hasProd, withAccess(actions.pickFolder),
            )
            if (ui.busy != null) {
                Text(stringResource(ui.busy), Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                LinearProgressIndicator(Modifier.fillMaxWidth())
            }
            s.game?.let { GameCard(it) }
            if (s.queue.isNotEmpty()) {
                Row(
                    Modifier.fillMaxWidth().testTag("queue"),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(pluralStringResource(R.plurals.queue, s.queue.size, s.queue.size), style = MaterialTheme.typography.titleMedium)
                        Text(s.queue.joinToString { it.title }, style = MaterialTheme.typography.bodyMedium)
                    }
                    TextButton(actions.clearQueue, enabled = idle) { Text(stringResource(R.string.clear)) }
                }
            } else {
                Choice("rom", stringResource(R.string.rom), s.rom?.name ?: stringResource(R.string.rom_hint), idle, withAccess(actions.pickRom))
                Choice(
                    "update", stringResource(R.string.update),
                    s.update?.name ?: stringResource(R.string.optional), idle, withAccess(actions.pickUpdate),
                    actions.clearUpdate.takeIf { s.update != null },
                )
                Choice(
                    "dlcs", stringResource(R.string.dlcs),
                    s.dlcs.joinToString { it.name }.ifEmpty { stringResource(R.string.optional) }, idle, withAccess(actions.pickDlcs),
                    actions.clearDlcs.takeIf { s.dlcs.isNotEmpty() },
                )
            }
            Choice("out", stringResource(R.string.out), s.out ?: stringResource(R.string.out_hint), idle, actions.pickOut)
            Check("merge", stringResource(R.string.merge_dlc), s.mergeDlc, idle, actions.setMergeDlc)
            MoreOptions(s, idle, actions)
            ui.error?.let { ErrorText(it) }
            if (!running) {
                Button(
                    onClick = withAccess(actions.extract),
                    Modifier.fillMaxWidth().testTag("extract"),
                    enabled = idle && canExtract(ui.hasProd, s, ui.state),
                ) { Text(stringResource(R.string.extract)) }
            } else {
                OutlinedButton(
                    actions.cancel, Modifier.fillMaxWidth().testTag("cancel"), enabled = ui.state != State.Cancelling,
                ) {
                    Text(stringResource(R.string.cancel))
                }
            }
            Status(ui.state)
        }
    }

    if (ui.games.isNotEmpty()) GameDialog(ui.games, actions)
    if (ui.folders.isNotEmpty()) FoldersDialog(ui.folders, s.options.folders, actions)

    if (askAccess) {
        AlertDialog(
            onDismissRequest = { askAccess = false },
            title = { Text(stringResource(R.string.access_title)) },
            text = { Text(stringResource(R.string.access_text)) },
            confirmButton = {
                TextButton({
                    askAccess = false
                    actions.openStorageSettings()
                }) { Text(stringResource(R.string.open_settings)) }
            },
            dismissButton = { TextButton({ askAccess = false }) { Text(stringResource(R.string.not_now)) } },
        )
    }
}

@Composable
private fun GameCard(game: Game) {
    Row(
        Modifier.fillMaxWidth().testTag("game"),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        GameIcon(game)
        Text(game.title, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
    }
}

/** Nothing if the game has no icon, or one that cannot be opened. */
@Composable
private fun GameIcon(game: Game) {
    val icon = remember(game) { game.icon?.let(::decodeIcon) }
    if (icon != null) Image(icon, contentDescription = null, Modifier.size(56.dp)) // the name is next to it
}

private fun decodeIcon(jpeg: ByteArray): ImageBitmap? {
    val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size, size)
    if (size.outWidth !in 1..MAX_ICON_SIDE || size.outHeight !in 1..MAX_ICON_SIDE) return null
    return BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size)?.asImageBitmap()
}

/** One game fills the screen; several go to the queue. */
@Composable
private fun GameDialog(games: List<Game>, actions: Actions) {
    // By position, which survives a rotation.
    var marked by rememberSaveable { mutableStateOf(emptyList<Int>()) }
    val usable = games.indices.filter { games[it].rom != null }
    AlertDialog(
        onDismissRequest = actions.closeGames,
        title = { Text(stringResource(R.string.which_game)) },
        text = {
            LazyColumn {
                if (usable.size > 1) {
                    item {
                        Check("all", stringResource(R.string.all_games), marked.size == usable.size, true) {
                            marked = if (it) usable else emptyList()
                        }
                    }
                }
                items(games.size) { i ->
                    val game = games[i]
                    val details = listOfNotNull(
                        stringResource(R.string.no_base).takeIf { game.rom == null },
                        stringResource(R.string.with_update, game.updateVersion).takeIf { game.update != null },
                        pluralStringResource(R.plurals.with_dlcs, game.dlcs.size, game.dlcs.size).takeIf { game.dlcs.isNotEmpty() },
                    )
                    val checked = i in marked
                    ListItem(
                        headlineContent = { Text(game.title) },
                        supportingContent = { if (details.isNotEmpty()) Text(details.joinToString(" · ")) },
                        leadingContent = { GameIcon(game) },
                        trailingContent = { Checkbox(checked, onCheckedChange = null, enabled = game.rom != null) },
                        modifier = Modifier.toggleable(checked, enabled = game.rom != null, role = Role.Checkbox) {
                            marked = if (it) marked + i else marked - i
                        },
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                { actions.pickGames(marked.sorted().map { games[it] }) }, Modifier.testTag("use-games"), enabled = marked.isNotEmpty(),
            ) { Text(stringResource(R.string.use)) }
        },
        dismissButton = { TextButton(actions.closeGames) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun FoldersDialog(folders: List<Folder>, chosen: Set<String>, actions: Actions) {
    val context = LocalContext.current
    val names = folders.map { it.name }
    var marked by rememberSaveable { mutableStateOf(names.filter { chosen.isEmpty() || it in chosen }) }
    AlertDialog(
        onDismissRequest = actions.closeFolders,
        title = { Text(stringResource(R.string.romfs_folders)) },
        text = {
            LazyColumn {
                item {
                    Check("all", stringResource(R.string.all_folders), marked.size == names.size, true) {
                        marked = if (it) names else emptyList()
                    }
                }
                items(folders) { folder ->
                    val name = if (folder.name == ROOT_FILES) stringResource(R.string.root_files) else folder.name
                    val size = Formatter.formatShortFileSize(context, folder.size)
                    Check("folder-${folder.name}", "$name · $size", folder.name in marked, true) {
                        marked = if (it) marked + folder.name else marked - folder.name
                    }
                }
            }
        },
        confirmButton = {
            TextButton({ actions.pickFolders(marked.toSet()) }, Modifier.testTag("use-folders"), enabled = marked.isNotEmpty()) {
                Text(stringResource(R.string.use))
            }
        },
        dismissButton = { TextButton(actions.closeFolders) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun MoreOptions(s: Selection, enabled: Boolean, actions: Actions) {
    var open by rememberSaveable { mutableStateOf(false) }
    val o = s.options
    // Closed, it must not hide that something will be left out.
    val label = if (o == Options()) R.string.more_options else R.string.more_options_changed
    TextButton({ open = !open }, Modifier.testTag("more")) { Text(stringResource(if (open) R.string.fewer_options else label)) }
    if (!open) return
    Check("exefs", stringResource(R.string.extract_exefs), o.exefs, enabled) { actions.setOptions(o.copy(exefs = it)) }
    Check("romfs", stringResource(R.string.extract_romfs), o.romfs, enabled) { actions.setOptions(o.copy(romfs = it)) }
    if (s.queue.isEmpty()) {
        val count = o.folders.size
        Choice(
            "folders", stringResource(R.string.romfs_folders),
            if (count == 0) stringResource(R.string.all_folders) else pluralStringResource(R.plurals.some_folders, count, count),
            enabled && o.romfs && s.rom != null, actions.listFolders,
            { actions.setOptions(o.copy(folders = emptySet())) }.takeIf { count > 0 },
        )
    }
    Check("verify", stringResource(R.string.verify), o.verify, enabled) { actions.setOptions(o.copy(verify = it)) }
}

@Composable
private fun Check(tag: String, label: String, checked: Boolean, enabled: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .toggleable(checked, enabled = enabled, role = Role.Checkbox, onValueChange = onChange)
            .testTag(tag)
            .padding(vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked, onCheckedChange = null, enabled = enabled)
        Text(label)
    }
}

@Composable
private fun ErrorText(message: String) {
    val context = LocalContext.current
    Text(message, color = MaterialTheme.colorScheme.error)
    OutlinedButton({ context.copyReport(message) }, Modifier.testTag("copy-error")) { Text(stringResource(R.string.copy_error)) }
}

@Composable
private fun Choice(
    tag: String,
    label: String,
    value: String,
    enabled: Boolean,
    onPick: () -> Unit,
    onClear: (() -> Unit)? = null,
) {
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        OutlinedButton(onPick, Modifier.testTag(tag), enabled = enabled) { Text(label) }
        Text(value, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
        if (onClear != null) {
            val description = stringResource(R.string.clear_item, label)
            TextButton(onClear, Modifier.semantics { contentDescription = description }, enabled = enabled) {
                Text(stringResource(R.string.clear))
            }
        }
    }
}

@Composable
private fun Status(state: State) {
    val context = LocalContext.current
    val title = when (state) {
        State.Idle -> return
        State.Checking -> R.string.checking
        is State.Running -> R.string.extracting
        State.Cancelling -> R.string.cancelling
        is State.Done -> R.string.done
        is State.QueueDone -> queueTitle(state)
        State.Cancelled -> R.string.cancelled
        is State.Failed -> R.string.failed
    }
    // Announced by screen readers when it changes; the numbers below are not, they change too often.
    Text(
        stringResource(title),
        Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        style = MaterialTheme.typography.titleMedium,
    )
    when (state) {
        State.Checking, State.Cancelling -> LinearProgressIndicator(Modifier.fillMaxWidth())
        is State.Running -> {
            state.game?.let { Text(it) }
            LinearProgressIndicator({ percent(state) / 100f }, Modifier.fillMaxWidth())
            Text(context.progressText(state))
        }
        is State.Done -> {
            val s = state.summary
            val speed = s.bytes * 1000 / state.millis.coerceAtLeast(1)
            val text = stringResource(
                R.string.summary,
                pluralStringResource(R.plurals.files, s.files.toInt(), s.files.toInt()),
                Formatter.formatShortFileSize(context, s.bytes),
                android.text.format.DateUtils.formatElapsedTime(state.millis / 1000),
                Formatter.formatShortFileSize(context, speed),
            )
            val times = stringResource(R.string.times, s.prepareMs / 1000f, s.readMs / 1000f, s.decodeMs / 1000f, s.writeMs / 1000f, s.createMs / 1000f)
            Text(text)
            Text(times, style = MaterialTheme.typography.bodySmall)
            OutlinedButton({ context.copyReport("$text\n$times") }, Modifier.testTag("copy-result")) {
                Text(stringResource(R.string.copy_result))
            }
            if (s.bundledUpdate) Text(stringResource(R.string.bundled_update))
            if (s.overwritten.isNotEmpty()) {
                Text(pluralStringResource(R.plurals.repeated, s.overwritten.size, s.overwritten.size))
                Text(s.overwritten.take(MAX_LISTED).joinToString("\n"), style = MaterialTheme.typography.bodySmall)
            }
        }
        is State.QueueDone -> {
            Text(context.queueText(state))
            state.stopped?.let { Text(it) }
            state.results.forEach { (title, error) ->
                Text(stringResource(if (error == null) R.string.queue_good else R.string.queue_bad, title))
                if (error != null) ErrorText(error)
            }
        }
        is State.Failed -> ErrorText(state.message)
        State.Idle, State.Cancelled -> {}
    }
}
