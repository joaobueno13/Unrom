package dev.unromfs.extractor

import android.graphics.BitmapFactory
import android.text.format.Formatter
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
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
import java.io.File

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
    val pickGame: (Game) -> Unit = {},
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
    val idle = !running && !ui.scanning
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
            if (ui.scanning) {
                Text(stringResource(R.string.scanning), Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                LinearProgressIndicator(Modifier.fillMaxWidth())
            }
            s.game?.let { GameCard(it) }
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
            Choice("out", stringResource(R.string.out), s.out ?: stringResource(R.string.out_hint), idle, actions.pickOut)
            Row(
                Modifier
                    .fillMaxWidth()
                    .toggleable(s.mergeDlc, enabled = idle, role = Role.Checkbox, onValueChange = actions.setMergeDlc)
                    .testTag("merge")
                    .padding(vertical = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Checkbox(s.mergeDlc, onCheckedChange = null, enabled = idle)
                Text(stringResource(R.string.merge_dlc))
            }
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

/** The name, or else the name of a file. */
private val Game.title: String
    get() = name ?: (rom ?: update ?: dlcs.firstOrNull())?.let { File(it).name }.orEmpty()

@Composable
private fun GameDialog(games: List<Game>, actions: Actions) {
    AlertDialog(
        onDismissRequest = actions.closeGames,
        title = { Text(stringResource(R.string.which_game)) },
        text = {
            LazyColumn {
                items(games) { game ->
                    val details = listOfNotNull(
                        stringResource(R.string.no_base).takeIf { game.rom == null },
                        stringResource(R.string.with_update, game.updateVersion).takeIf { game.update != null },
                        pluralStringResource(R.plurals.with_dlcs, game.dlcs.size, game.dlcs.size).takeIf { game.dlcs.isNotEmpty() },
                    )
                    ListItem(
                        headlineContent = { Text(game.title) },
                        supportingContent = { if (details.isNotEmpty()) Text(details.joinToString(" · ")) },
                        leadingContent = { GameIcon(game) },
                        modifier = Modifier.clickable(enabled = game.rom != null, role = Role.Button) { actions.pickGame(game) },
                    )
                }
            }
        },
        confirmButton = { TextButton(actions.closeGames) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun ErrorText(message: String) {
    val context = LocalContext.current
    Text(message, color = MaterialTheme.colorScheme.error)
    OutlinedButton({ context.copyError(message) }, Modifier.testTag("copy-error")) { Text(stringResource(R.string.copy_error)) }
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
            LinearProgressIndicator({ percent(state) / 100f }, Modifier.fillMaxWidth())
            Text(context.progressText(state))
        }
        is State.Done -> {
            val s = state.summary
            val speed = s.bytes * 1000 / state.millis.coerceAtLeast(1)
            Text(
                stringResource(
                    R.string.summary,
                    pluralStringResource(R.plurals.files, s.files.toInt(), s.files.toInt()),
                    Formatter.formatShortFileSize(context, s.bytes),
                    android.text.format.DateUtils.formatElapsedTime(state.millis / 1000),
                    Formatter.formatShortFileSize(context, speed),
                ),
            )
            if (s.bundledUpdate) Text(stringResource(R.string.bundled_update))
            if (s.overwritten.isNotEmpty()) {
                Text(pluralStringResource(R.plurals.repeated, s.overwritten.size, s.overwritten.size))
                Text(s.overwritten.take(MAX_LISTED).joinToString("\n"), style = MaterialTheme.typography.bodySmall)
            }
        }
        is State.Failed -> ErrorText(state.message)
        State.Idle, State.Cancelled -> {}
    }
}
