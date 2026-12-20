package dev.unromfs.extractor

import android.text.format.Formatter
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What the browser is open to pick. */
enum class Pick { FILE, FILES, FOLDER }

/**
 * Picks files or a folder by path. The system picker leaves .nsp files out of the list on some phones; with
 * all-files access the app can show the folder as it is. [folder] null shows the [volumes].
 */
@Composable
fun FileBrowser(
    volumes: List<Volume>,
    folder: File?,
    pick: Pick,
    onFolder: (File?) -> Unit,
    onPick: (List<File>) -> Unit,
    onClose: () -> Unit,
) {
    var chosen by rememberSaveable { mutableStateOf(emptyList<String>()) }
    val up = { if (folder == null) onClose() else onFolder(parentFolder(folder, volumes)) }
    BackHandler(onBack = up)

    Scaffold { insets ->
        Column(
            Modifier.fillMaxSize().padding(insets).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(folder?.path ?: stringResource(R.string.volumes), style = MaterialTheme.typography.titleMedium)
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                if (folder != null) OutlinedButton(up, Modifier.testTag("up")) { Text(stringResource(R.string.up)) }
                TextButton(onClose) { Text(stringResource(R.string.cancel)) }
            }
            if (folder == null) {
                LazyColumn(Modifier.weight(1f)) {
                    items(volumes) { v ->
                        ListItem({ Text(v.name) }, Modifier.clickable { onFolder(v.dir) }, supportingContent = { Text(v.dir.path) })
                    }
                }
            } else {
                // A new folder starts with a new list and scroll position.
                key(folder) {
                    FolderList(
                        folder, Modifier.weight(1f), chosen.takeIf { pick == Pick.FILES }, onFolder,
                        onFile = when (pick) {
                            Pick.FILE -> { file -> onPick(listOf(file)) }
                            Pick.FILES -> { file -> if (file.path in chosen) chosen -= file.path else chosen += file.path }
                            Pick.FOLDER -> null
                        },
                    )
                }
            }
            if (pick == Pick.FOLDER && folder != null) {
                Button({ onPick(listOf(folder)) }, Modifier.fillMaxWidth().testTag("use")) {
                    Text(stringResource(R.string.use_folder))
                }
            }
            if (chosen.isNotEmpty()) {
                Button({ onPick(chosen.map(::File)) }, Modifier.fillMaxWidth().testTag("use")) {
                    Text(pluralStringResource(R.plurals.use_files, chosen.size, chosen.size))
                }
            }
        }
    }
}

/** [chosen] null means that one tap picks the file; [onFile] null, that files are only shown. */
@Composable
private fun FolderList(
    folder: File,
    modifier: Modifier,
    chosen: List<String>?,
    onFolder: (File) -> Unit,
    onFile: ((File) -> Unit)?,
) {
    val context = LocalContext.current
    var loading by remember { mutableStateOf(true) }
    var entries by remember { mutableStateOf<List<Entry>?>(null) }
    LaunchedEffect(folder) {
        entries = withContext(Dispatchers.IO) { listFolder(folder) }
        loading = false
    }
    val list = entries
    when {
        loading -> Box(modifier) { LinearProgressIndicator(Modifier.fillMaxWidth()) } // or it fills the height
        list == null -> Text(stringResource(R.string.unreadable_folder), modifier, MaterialTheme.colorScheme.error)
        list.isEmpty() -> Text(stringResource(R.string.empty_folder), modifier)
        else -> LazyColumn(modifier) {
            items(list, key = { it.file.name }) { entry ->
                val file = entry.file
                val checked = chosen?.contains(file.path) == true
                ListItem(
                    headlineContent = { Text(file.name) },
                    supportingContent = {
                        Text(if (entry.isDir) stringResource(R.string.folder) else Formatter.formatShortFileSize(context, entry.size))
                    },
                    trailingContent = if (chosen != null && !entry.isDir) {
                        { Checkbox(checked, onCheckedChange = null) }
                    } else {
                        null
                    },
                    modifier = when {
                        entry.isDir -> Modifier.clickable { onFolder(file) }
                        onFile == null -> Modifier
                        chosen != null -> Modifier.toggleable(checked, role = Role.Checkbox) { onFile(file) }
                        else -> Modifier.clickable { onFile(file) }
                    },
                )
            }
        }
    }
}
