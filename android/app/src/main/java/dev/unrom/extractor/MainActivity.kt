package dev.unrom.extractor

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.storage.StorageManager
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.ManagedActivityResultLauncher
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.activity.result.contract.ActivityResultContracts.OpenDocumentTree
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import java.io.File

private val ANY_FILE = arrayOf("*/*")

/** What the file browser is open for. */
private enum class Target { GAME, ROM, UPDATE, DLCS }

class MainActivity : ComponentActivity() {
    private val model: ExtractorViewModel by viewModels()
    private val notifications = registerForActivityResult(RequestPermission()) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // A change of language recreates the activity.
        Native.setEnglish(resources.getBoolean(R.bool.english))
        setContent {
            MaterialTheme(colors()) {
                val ui by model.ui.collectAsStateWithLifecycle()
                var target by rememberSaveable { mutableStateOf<Target?>(null) }
                var folder by rememberSaveable { mutableStateOf(volumes().singleOrNull()?.dir?.path) }
                val actions = actions { target = it }
                val screens = rememberSaveableStateHolder() // keeps the scroll position of the main screen
                when (val open = target) {
                    null -> screens.SaveableStateProvider("main") { ExtractorScreen(ui, actions) }
                    else -> FileBrowser(
                        volumes = remember { volumes() },
                        folder = folder?.let(::File),
                        pick = when (open) {
                            Target.GAME -> Pick.FOLDER
                            Target.ROM, Target.UPDATE -> Pick.FILE
                            Target.DLCS -> Pick.FILES
                        },
                        onFolder = { folder = it?.path },
                        onPick = { files ->
                            pick(open, files)
                            target = null
                        },
                        onClose = { target = null },
                    )
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        // Asked on opening, once the access screen is out of the way; refusing does not stop anything.
        if (Build.VERSION.SDK_INT >= 33 && Environment.isExternalStorageManager() && !model.askedNotifications) {
            model.askedNotifications = true
            notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    private fun pick(target: Target, files: List<File>) = when (target) {
        Target.GAME -> model.pickFolder(files.first())
        Target.ROM -> model.pickRom(Uri.fromFile(files.first()))
        Target.UPDATE -> model.pickUpdate(Uri.fromFile(files.first()))
        Target.DLCS -> model.pickDlcs(files.map(Uri::fromFile))
    }

    private fun volumes(): List<Volume> = getSystemService(StorageManager::class.java).storageVolumes.mapNotNull { v ->
        v.directory?.takeIf(File::canRead)?.let { Volume(v.getDescription(this), it) }
    }

    @Composable
    private fun actions(browse: (Target) -> Unit): Actions {
        val prod = filePicker(model::importProd)
        val title = filePicker(model::importTitle)
        val out = rememberLauncherForActivityResult(OpenDocumentTree()) { if (it != null) model.pickOut(it) }
        return Actions(
            hasStorageAccess = Environment::isExternalStorageManager,
            openStorageSettings = ::openStorageSettings,
            pickProd = { prod.launch(ANY_FILE) },
            pickTitle = { title.launch(ANY_FILE) },
            removeTitle = model::removeTitle,
            pickFolder = { browse(Target.GAME) },
            pickGames = model::pickGames,
            clearQueue = model::clearQueue,
            listFolders = model::listFolders,
            pickFolders = model::pickFolders,
            closeFolders = model::closeFolders,
            setOptions = model::setOptions,
            closeGames = model::closeGames,
            pickRom = { browse(Target.ROM) },
            pickUpdate = { browse(Target.UPDATE) },
            clearUpdate = model::clearUpdate,
            pickDlcs = { browse(Target.DLCS) },
            clearDlcs = model::clearDlcs,
            pickOut = { out.launch(null) },
            setMergeDlc = model::setMergeDlc,
            extract = model::extract,
            cancel = Extraction::cancel,
        )
    }

    @Composable
    private fun filePicker(onPick: (Uri) -> Unit): ManagedActivityResultLauncher<Array<String>, Uri?> =
        rememberLauncherForActivityResult(OpenDocument()) { if (it != null) onPick(it) }

    private fun openStorageSettings() {
        try {
            val app = Uri.fromParts("package", packageName, null)
            startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, app))
        } catch (_: ActivityNotFoundException) {
            startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
        }
    }
}

@Composable
private fun colors() = when {
    Build.VERSION.SDK_INT >= 31 && isSystemInDarkTheme() -> dynamicDarkColorScheme(LocalContext.current)
    Build.VERSION.SDK_INT >= 31 -> dynamicLightColorScheme(LocalContext.current)
    isSystemInDarkTheme() -> darkColorScheme()
    else -> lightColorScheme()
}
